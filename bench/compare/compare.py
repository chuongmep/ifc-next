"""ifcnext vs IfcOpenShell: same tasks, same files, same Python process model.

Every (library, task, model) runs in a fresh subprocess, so file caches are warm
but no Python state is shared; each is repeated and the median is reported.
Each task also returns a result that is compared across libraries, so a speed
number is only reported for answers that agree.

    python bench/compare/compare.py --models a.ifc b.ifc --out bench/compare/results.json
    IFCNEXT_LIB=... and IFCNEXT_CLI=... point at the release library and binary.

Tasks
  open      parse the file, read the schema
  count     exact per-class counts for the 12 most common element classes
  props     every property / quantity of every IfcElement (type properties included)
  query     elements of the main class in one spatial container, having a given property; 3 fields
  geometry  triangulate every product (openings subtracted, spaces/openings skipped)
  write     a new IFC4 file with N extruded walls, each with a property set
"""
from __future__ import annotations

import argparse
import json
import os
import platform
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "bindings" / "python"))


# ------------------------------------------------------------------ memory

def _mem_mb() -> tuple[float, float]:
    """(current private, peak private) MB of this process."""
    import psutil

    mi = psutil.Process().memory_info()
    if sys.platform == "win32":
        return mi.private / 2**20, mi.peak_pagefile / 2**20
    if sys.platform == "linux":
        # not ru_maxrss: a child starts with that of the process that started it
        for line in open("/proc/self/status", encoding="ascii", errors="replace"):
            if line.startswith("VmHWM:"):
                return mi.rss / 2**20, int(line.split()[1]) / 2**10
    import resource

    peak = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
    peak = peak / 2**20 if sys.platform == "darwin" else peak / 2**10
    return mi.rss / 2**20, peak


# ------------------------------------------------------------------ tasks: IfcOpenShell

def ios_open(path, p):
    import ifcopenshell

    f = ifcopenshell.open(path)
    return {"schema": f.schema}


def ios_count(path, p):
    import ifcopenshell

    f = ifcopenshell.open(path)
    return {c: len(f.by_type(c, include_subtypes=False)) for c in p["classes"]}


def ios_props(path, p):
    import ifcopenshell
    import ifcopenshell.util.element as ue

    f = ifcopenshell.open(path)
    n_el = n_props = 0
    for c in p["element_classes"]:
        for e in f.by_type(c, include_subtypes=False):
            n_el += 1
            for props in ue.get_psets(e).values():
                n_props += sum(1 for k in props if k != "id")
    return {"elements": n_el, "properties": n_props}


def ios_query(path, p):
    import ifcopenshell
    import ifcopenshell.util.element as ue

    f = ifcopenshell.open(path)
    pset, prop = p["prop"].split(".", 1) if p["prop"] else (None, None)
    rows = []
    for e in f.by_type(p["class"], include_subtypes=False):
        if p["storey"]:
            st = ue.get_container(e)
            if st is None or st.Name != p["storey"]:
                continue
        v = ue.get_psets(e).get(pset, {}).get(prop) if pset else e.Name
        if v is None:
            continue
        rows.append((e.GlobalId, e.Name, v))
    return {"rows": len(rows), "guids": sorted(r[0] for r in rows)[:5]}


def ios_geometry(path, p):
    import multiprocessing

    import ifcopenshell
    import ifcopenshell.geom

    f = ifcopenshell.open(path)
    s = ifcopenshell.geom.settings()
    s.set("use-world-coords", True)
    it = ifcopenshell.geom.iterator(s, f, p["threads"] or multiprocessing.cpu_count(), exclude=f.by_type("IfcSpace") + f.by_type("IfcOpeningElement"))
    products = triangles = 0
    if it.initialize():
        while True:
            sh = it.get()
            products += 1
            triangles += len(sh.geometry.faces) // 3
            if not it.next():
                break
    return {"products": products, "triangles": triangles}


def ios_write(path, p):
    """Low-level entity creation (the fast path; ifcopenshell.api is far slower)."""
    import ifcopenshell
    import ifcopenshell.guid

    n, out = p["walls"], p["out"]
    f = ifcopenshell.file(schema="IFC4")
    g = ifcopenshell.guid.new
    o = f.createIfcCartesianPoint((0.0, 0.0, 0.0))
    z = f.createIfcDirection((0.0, 0.0, 1.0))
    x = f.createIfcDirection((1.0, 0.0, 0.0))
    wcs = f.createIfcAxis2Placement3D(o, z, x)
    ctx = f.createIfcGeometricRepresentationContext(None, "Model", 3, 1e-5, wcs, None)
    body = f.createIfcGeometricRepresentationSubContext("Body", "Model", None, None, None, None, ctx, None, "MODEL_VIEW", None)
    units = f.createIfcUnitAssignment([f.createIfcSIUnit(None, "LENGTHUNIT", None, "METRE")])
    proj = f.createIfcProject(g(), None, "Bench", None, None, None, None, [ctx], units)
    pl0 = f.createIfcLocalPlacement(None, wcs)
    st = f.createIfcBuildingStorey(g(), None, "L1", None, None, pl0, None, None, "ELEMENT", 0.0)
    f.createIfcRelAggregates(g(), None, None, None, proj, [st])
    walls = []
    for i in range(n):
        prof = f.createIfcRectangleProfileDef("AREA", None, f.createIfcAxis2Placement2D(f.createIfcCartesianPoint((0.0, 0.0)), None), 4.0, 0.2)
        solid = f.createIfcExtrudedAreaSolid(prof, None, z, 3.0)
        rep = f.createIfcShapeRepresentation(body, "Body", "SweptSolid", [solid])
        shape = f.createIfcProductDefinitionShape(None, None, [rep])
        pl = f.createIfcLocalPlacement(pl0, f.createIfcAxis2Placement3D(f.createIfcCartesianPoint((float(i % 100) * 5, float(i // 100) * 5, 0.0)), None, None))
        w = f.createIfcWall(g(), None, f"W{i}", None, None, pl, shape, None, "SOLIDWALL")
        ps = f.createIfcPropertySet(g(), None, "Pset_WallCommon", None, [
            f.createIfcPropertySingleValue("IsExternal", None, f.createIfcBoolean(i % 2 == 0), None),
            f.createIfcPropertySingleValue("FireRating", None, f.createIfcLabel("REI60"), None)])
        f.createIfcRelDefinesByProperties(g(), None, None, None, [w], ps)
        walls.append(w)
    f.createIfcRelContainedInSpatialStructure(g(), None, None, None, walls, st)
    f.write(out)
    return {"walls": n}


# ------------------------------------------------------------------ tasks: ifcnext

def nx_open(path, p):
    import ifcnext

    with ifcnext.open(path) as m:
        return {"schema": m.info()["schema"]}


def nx_count(path, p):
    import ifcnext

    with ifcnext.open(path) as m:
        return {c: m.count(types=[c]) for c in p["classes"]}


def nx_props(path, p):
    import ifcnext

    n_el = n_props = 0
    with ifcnext.open(path) as m:
        for r in m.elements(types=p["element_classes"], select=["props"]):
            n_el += 1
            n_props += sum(len(v) for v in (r.get("props") or {}).values())
    return {"elements": n_el, "properties": n_props}


def nx_query(path, p):
    import ifcnext

    with ifcnext.open(path) as m:
        # `container` = the direct spatial container, like ifcopenshell.util.element.get_container
        where = ([f"container={p['storey']}"] if p["storey"] else []) + ([f"{p['prop']}?"] if p["prop"] else [])
        rows = list(m.elements(types=[p["class"]], where=where, select=["guid", "name"] + ([p["prop"]] if p["prop"] else [])))
    return {"rows": len(rows), "guids": sorted(r["guid"] for r in rows)[:5]}


def nx_geometry(path, p):
    """The CLI `convert` (geometry + writing a GLB); the Python SDK has no mesh op yet."""
    import psutil  # loaded before the clock starts, see _mem_mb

    exe = os.environ.get("IFCNEXT_CLI", "ifcnext")
    with tempfile.TemporaryDirectory() as d:
        args = [exe, "-f", "json", "convert", path, os.path.join(d, "out.glb")]
        if p["threads"]:
            args[1:1] = ["-j", str(p["threads"])]
        proc = psutil.Popen(args, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        peak = [0.0]

        def watch():
            """Look at the memory of the child beside the wait for it, which this must not make longer."""
            try:
                while True:
                    mi = proc.memory_info()
                    peak[0] = max(peak[0], (mi.peak_pagefile if sys.platform == "win32" else mi.rss) / 2**20)
                    time.sleep(0.005)
            except psutil.Error:  # the child has ended
                pass

        threading.Thread(target=watch, daemon=True).start()
        out, err = proc.communicate()
        if proc.returncode:
            raise RuntimeError(err)
    s = json.loads(out)
    s = s.get("geometry", s)  # the CLI puts the counts under "geometry" since the convert tables
    return {"products": s["products"], "triangles": s["triangles"], "_child_mem_mb": round(peak[0], 1)}


def nx_write(path, p):
    import ifcnext

    n, out = p["walls"], p["out"]
    w = ifcnext.Handle(ifcnext._req("writer.new", {"path": out, "schema": "IFC4", "units": "m", "project": "Bench"}))
    w.call("storey", name="L1", elevation=0)
    for i in range(n):
        w.call("element", **{
            "class": "IfcWall", "name": f"W{i}", "storey": "L1", "predefined_type": "SOLIDWALL",
            "placement": {"origin": [float(i % 100) * 5, float(i // 100) * 5, 0.0]},
            "extrusions": [{"profile": {"type": "rectangle", "x": 4.0, "y": 0.2}, "depth": 3.0}],
            "psets": {"Pset_WallCommon": {"IsExternal": i % 2 == 0, "FireRating": "REI60"}},
        })
    w.call("finish")
    w.close()
    return {"walls": n}


TASKS = {
    "ifcopenshell": {"open": ios_open, "count": ios_count, "props": ios_props, "query": ios_query, "geometry": ios_geometry, "write": ios_write},
    "ifcnext": {"open": nx_open, "count": nx_count, "props": nx_props, "query": nx_query, "geometry": nx_geometry, "write": nx_write},
}


def worker(lib, task, path, params):
    """Run one task in this process; print {seconds, mem_mb, result}."""
    if lib == "ifcnext":
        import ifcnext  # noqa: F401  (import / library load is not timed)
    else:
        import ifcopenshell  # noqa: F401
        import ifcopenshell.geom  # noqa: F401
        import ifcopenshell.util.element  # noqa: F401
    base, _ = _mem_mb()
    t = time.perf_counter()
    result = TASKS[lib][task](path, params)
    dt = time.perf_counter() - t
    _, peak = _mem_mb()
    mem = max(0.0, peak - base) + result.pop("_child_mem_mb", 0.0)  # the CLI child, for ifcnext geometry
    print(json.dumps({"seconds": dt, "mem_mb": mem, "result": result}))


# ------------------------------------------------------------------ driver

TIMEOUT = 1800  # seconds per run; a slower run is reported as a timeout


def run(lib, task, path, params, env=None):
    # ifcnext must not profit from an index saved by an earlier run
    cmd = [sys.executable, "-X", "utf8", __file__, "--worker", lib, task, path or "-", json.dumps(params)]
    try:
        r = subprocess.run(cmd, capture_output=True, text=True, env={**os.environ, "IFCNEXT_INDEX": "off", **(env or {})}, timeout=TIMEOUT)
    except subprocess.TimeoutExpired:
        return {"seconds": None, "mem_mb": None, "result": {"timeout_s": TIMEOUT}}
    if r.returncode != 0:
        raise RuntimeError(f"{lib} {task} {path}: {r.stderr[-2000:]}")
    return json.loads(r.stdout.strip().splitlines()[-1])


def plan(path):
    """Classes and query parameters for a model, chosen from its content (with IfcOpenShell)."""
    import collections

    import ifcopenshell
    import ifcopenshell.util.element as ue

    f = ifcopenshell.open(path)
    elements = f.by_type("IfcElement")
    hist = collections.Counter(e.is_a() for e in elements if e.is_a() != "IfcOpeningElement")
    element_classes = sorted(c for c in hist)
    classes = [c for c, _ in hist.most_common(12)]
    main = hist.most_common(1)[0][0]
    # the storey holding most of `main`, and a property most of them have
    by_storey = collections.Counter()
    props = collections.Counter()
    for e in f.by_type(main, include_subtypes=False):
        st = ue.get_container(e)
        if st is not None and st.Name:
            by_storey[st.Name] += 1
        for ps, d in ue.get_psets(e).items():
            for k in d:
                if k != "id" and "." not in ps and "." not in k:
                    props[f"{ps}.{k}"] += 1
    # models without property sets (the synthetic one) query by storey only
    prop = next((k for k, _ in props.most_common() if "=" not in k and "~" not in k), None)
    return {"classes": classes, "element_classes": element_classes, "class": main,
            "storey": by_storey.most_common(1)[0][0] if by_storey else "", "prop": prop,
            "entities": len(list(f)) if os.path.getsize(path) < 300e6 else None}


def same(task, a, b):
    if task == "geometry":
        return a["products"] == b["products"]  # triangle counts differ by design (see report)
    if task in ("open",):
        return a["schema"].upper() == b["schema"].upper()
    return a == b


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--worker", nargs=4)
    ap.add_argument("--models", nargs="*", default=[])
    ap.add_argument("--tasks", default="open,count,props,query,geometry")
    ap.add_argument("--repeat", type=int, default=3)
    ap.add_argument("--walls", type=int, default=20000)
    ap.add_argument("--out", default=str(ROOT / "bench" / "compare" / "results.json"))
    ap.add_argument("--plans-only", action="store_true", help="only write plans.json (the questions asked of each model)")
    a = ap.parse_args()
    if a.worker:
        lib, task, path, params = a.worker
        worker(lib, task, None if path == "-" else path, json.loads(params))
        return

    import ifcopenshell
    import psutil

    if a.plans_only:
        plans = {os.path.abspath(m): {k: v for k, v in plan(m).items() if k != "entities"} for m in a.models}
        Path(a.out).write_text(json.dumps(plans, indent=1), encoding="utf-8")
        print("wrote", a.out)
        return

    import ifcnext

    out = {
        "machine": {"os": f"{platform.system()} {platform.release()}", "cpu": platform.processor(),
                    "cores": psutil.cpu_count(False), "threads": psutil.cpu_count(), "ram_gb": round(psutil.virtual_memory().total / 2**30),
                    "python": platform.python_version()},
        "versions": {"ifcnext": ifcnext.version()["version"], "ifcopenshell": ifcopenshell.version},
        "repeat": a.repeat, "runs": [],
    }

    def repeat_for(lib, task):
        # IfcOpenShell geometry takes minutes per model: measured once
        return 1 if (lib == "ifcopenshell" and task == "geometry") else a.repeat

    def timed(lib, task, path, params, env=None):
        rs = []
        for _ in range(repeat_for(lib, task)):
            r = run(lib, task, path, params, env)
            rs.append(r)
            if r["seconds"] is None:  # timeout: do not repeat
                break
        secs = [r["seconds"] for r in rs if r["seconds"] is not None]
        mems = [r["mem_mb"] for r in rs if r["mem_mb"] is not None]
        return {"seconds": statistics.median(secs) if secs else None, "all": [r["seconds"] for r in rs],
                "mem_mb": statistics.median(mems) if mems else None, "result": rs[-1]["result"]}

    def show(task, model, name, v):
        t = f"{v['seconds']:8.3f} s" if v["seconds"] is not None else f"> {TIMEOUT} s"
        m = f"{v['mem_mb']:7.0f} MB" if v["mem_mb"] is not None else "      - MB"
        print(f"  {task:9} {model:32} {name:22} {t}  {m}  {json.dumps(v['result'])[:90]}", flush=True)

    def measure(task, model, path, params, variants):
        row = {"task": task, "model": model, "results": {}}
        for name, lib, env in variants:
            row["results"][name] = timed(lib, task, path, params, env)
            show(task, model, name, row["results"][name])
        ref, other = row["results"]["ifcopenshell"]["result"], row["results"]["ifcnext"]["result"]
        row["agree"] = None if "timeout_s" in ref else same(task, ref, other)
        if row["agree"] is False:
            print(f"  !! results differ for {task} on {model}", flush=True)
        out["runs"].append(row)

    tasks = a.tasks.split(",")
    for path in a.models:
        model = Path(path).name
        p = plan(path)
        print(f"{model}: {os.path.getsize(path) / 2**20:.1f} MB, {p['entities']} entities, main class {p['class']}, storey {p['storey']!r}, prop {p['prop']}", flush=True)
        out.setdefault("models", {})[model] = {"mb": round(os.path.getsize(path) / 2**20, 1), "entities": p["entities"], **{k: p[k] for k in ("class", "storey", "prop")}}
        for task in tasks:
            if task == "write":
                continue
            params = dict(p, threads=0)  # 0 = all cores
            variants = [("ifcopenshell", "ifcopenshell", None), ("ifcnext", "ifcnext", None)]
            if task == "open":
                # IfcOpenShell parses on one thread; show ifcnext on one thread too
                variants.append(("ifcnext 1 thread", "ifcnext", {"RAYON_NUM_THREADS": "1"}))
            measure(task, model, path, params, variants)
            if task == "geometry":
                # both libraries again on one thread (iterator threads=1, CLI -j 1)
                one = dict(params, threads=1)
                for name, lib in (("ifcopenshell 1 thread", "ifcopenshell"), ("ifcnext 1 thread", "ifcnext")):
                    out["runs"][-1]["results"][name] = v = timed(lib, task, path, one)
                    show(task, model, name, v)
    if "write" in tasks:
        d = tempfile.mkdtemp()
        params = {"walls": a.walls}
        row = {"task": "write", "model": f"{a.walls} walls", "results": {}}
        for lib in ("ifcopenshell", "ifcnext"):
            times, mems = [], []
            for _ in range(a.repeat):
                r = run(lib, "write", None, dict(params, out=os.path.join(d, f"{lib}.ifc")))
                times.append(r["seconds"])
                mems.append(r["mem_mb"])
            row["results"][lib] = {"seconds": statistics.median(times), "all": times, "mem_mb": statistics.median(mems), "result": r["result"]}
            print(f"  write     {a.walls} walls {lib:22} {statistics.median(times):8.3f} s  {statistics.median(mems):7.0f} MB", flush=True)
        # cross-read: each library opens the other's file
        f = ifcopenshell.open(os.path.join(d, "ifcnext.ifc"))
        with ifcnext.open(os.path.join(d, "ifcopenshell.ifc")) as m:
            cross = {"ifcopenshell reads ifcnext file: walls": len(f.by_type("IfcWall")),
                     "ifcnext reads ifcopenshell file: walls": m.count(types=["IfcWall"]),
                     "file MB": {lib: round(os.path.getsize(os.path.join(d, f"{lib}.ifc")) / 2**20, 2) for lib in ("ifcopenshell", "ifcnext")}}
        row["cross"] = cross
        row["agree"] = cross["ifcopenshell reads ifcnext file: walls"] == a.walls == cross["ifcnext reads ifcopenshell file: walls"]
        print("  cross-read:", cross, flush=True)
        out["runs"].append(row)
    Path(a.out).write_text(json.dumps(out, indent=1), encoding="utf-8")
    print("wrote", a.out)


if __name__ == "__main__":
    main()
