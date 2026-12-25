"""ifcnext against IfcOpenShell (Python) and IFClite (Node.js) on the same questions.

    python libraries.py MODEL.ifc [MODEL.ifc ...] [--tasks open,count,...] [--write]

The tasks are the ones of bench/compare. Each run is a fresh process; a time leaves out the start of
Python or Node and the import of the library. `cold` has no saved index, `warm` has one. The memory is
the peak private memory of the whole process, so it includes the interpreter.
"""
import argparse
import json
import os
import statistics
import sys
import time

from common import CLI, DATA, ROOT, clear_cache, run, say, save, settle

COMPARE = ROOT / "bench" / "compare"
sys.path.insert(0, str(COMPARE))
os.environ.setdefault("IFCNEXT_LIB", str(ROOT / "target/release/libifcnext.so"))

if len(sys.argv) > 1 and sys.argv[1] == "--worker":
    import compare as C

    lib, task, path, params = sys.argv[2:]
    if lib == "ifcnext":
        import ifcnext  # noqa: F401
    else:
        import ifcopenshell.geom  # noqa: F401
        import ifcopenshell.util.element  # noqa: F401
    t = time.perf_counter()
    result = C.TASKS[lib][task](None if path == "-" else path, json.loads(params))
    dt = time.perf_counter() - t
    result.pop("_child_mem_mb", None)
    print(json.dumps({"seconds": dt, "result": result}))
    sys.exit()

ap = argparse.ArgumentParser()
ap.add_argument("models", nargs="*")
ap.add_argument("--tasks", default="open,count,props,query,geometry")
ap.add_argument("--repeat", type=int, default=5)
ap.add_argument("--write", action="store_true")
ap.add_argument("--out", default="libraries.json")
a = ap.parse_args()

import compare as C  # noqa: E402

OUT = json.loads((DATA / a.out).read_text()) if (DATA / a.out).exists() else {"models": {}, "runs": []}


def once(side, lib, task, path, params, env=None):
    args = [lib, task, path or "-", json.dumps(params)]
    cmd = [sys.executable, "-X", "utf8", __file__, "--worker", *args] if side == "python" else ["node", "--max-old-space-size=12000", str(COMPARE / "node_compare.mjs"), "--worker", *args]
    r = run(cmd, timeout=2400, env=env)
    settle()
    if r["rc"] != 0:
        return {"seconds": None, "mb": r["mb"], "result": {"error": str(r["rc"]) + " " + r["err"][-300:]}}
    return {**json.loads(r["out"].strip().splitlines()[-1]), "mb": r["mb"]}


def measure(model, task, name, side, lib, path, params, reps, env=None, before=None):
    rs = []
    for _ in range(reps):
        if before:
            before()
        rs.append(once(side, lib, task, path, params, env))
        if rs[-1]["seconds"] is None:
            break
    s = [r["seconds"] for r in rs if r["seconds"] is not None]
    row = {"model": model, "task": task, "name": name, "side": side, "median_s": statistics.median(s) if s else None, "all_s": s,
           "mb": statistics.median(r["mb"] for r in rs), "result": rs[-1]["result"]}
    OUT["runs"] = [r for r in OUT["runs"] if (r["model"], r["task"], r["name"]) != (model, task, name)] + [row]
    save(a.out, OUT)
    say(f"{model[:22]:22} {task:9} {name:22} {row['median_s'] or -1:9.4f} s {row['mb']:7.0f} MB {json.dumps(row['result'])[:100]}")


for path in a.models:
    path = os.path.abspath(path)
    model = os.path.basename(path)
    plan = C.plan(path)
    OUT["models"][model] = {"bytes": os.path.getsize(path), "entities": plan["entities"], "class": plan["class"], "container": plan["storey"], "prop": plan["prop"]}
    p = dict(plan, threads=0)
    one = dict(plan, threads=1)
    for task in a.tasks.split(","):
        geo = task == "geometry"
        measure(model, task, "ifcopenshell", "python", "ifcopenshell", path, p, 1 if geo else a.repeat)
        measure(model, task, "ifclite", "node", "ifclite", path, p, 3 if geo else a.repeat)
        measure(model, task, "ifcnext cold", "python", "ifcnext", path, p, a.repeat, before=clear_cache)
        measure(model, task, "ifcnext node cold", "node", "ifcnext", path, p, a.repeat, before=clear_cache)
        if task in ("open", "geometry"):
            measure(model, task, "ifcnext 1 thread", "python", "ifcnext", path, one, a.repeat, env={"RAYON_NUM_THREADS": "1"}, before=clear_cache)
        clear_cache()
        run([CLI, "index", path])
        settle()
        measure(model, task, "ifcnext warm", "python", "ifcnext", path, p, a.repeat)
        measure(model, task, "ifcnext node warm", "node", "ifcnext", path, p, a.repeat)
    clear_cache()

if a.write:
    import ifcopenshell

    files = {}
    for name, side, lib in (("ifcopenshell", "python", "ifcopenshell"), ("ifclite", "node", "ifclite"), ("ifcnext cold", "python", "ifcnext"), ("ifcnext node cold", "node", "ifcnext")):
        out = f"/tmp/bench-write-{name.replace(' ', '-')}.ifc"
        measure("20000 walls", "write", name, side, lib, None, {"walls": 20000, "out": out}, a.repeat)
        clear_cache()
        n = json.loads(run([CLI, "-f", "json", "elements", out, "-t", "IfcWall", "--count"])["out"])
        files[name] = {"bytes": os.path.getsize(out), "walls_ifcopenshell": len(ifcopenshell.open(out).by_type("IfcWall")), "walls_ifcnext": n}
        os.remove(out)
    OUT["write_files"] = files
    save(a.out, OUT)
    say(files)
