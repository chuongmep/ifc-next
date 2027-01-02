"""Build bench/COMPARISON.md, the benchmark tables of README.md and the charts of docs/assets/ from the measured results.

    python bench/compare/report.py

It reads results.json (IfcOpenShell) and results-node.json (IFClite), measured on Revit models, and
results-public.json and results-node-public.json (IFClite, web-ifc), measured on public models.
"""
from __future__ import annotations

import json
import math
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
PY = json.loads((HERE / "results.json").read_text(encoding="utf-8"))
NODE = json.loads((HERE / "results-node.json").read_text(encoding="utf-8"))
PUBLIC_PY = json.loads((HERE / "results-public.json").read_text(encoding="utf-8"))
PUBLIC_COMMIT, PUBLIC_DATE = "`dev` at 1a52b74", "2027-01-01"
PUBLIC_NODE = json.loads((HERE / "results-node-public.json").read_text(encoding="utf-8"))

TASKS = {
    "open": "Open + parse",
    "count": "Count 12 classes",
    "props": "All properties of every element",
    "query": "Filtered query (container + property)",
    "geometry": "Triangulate every product",
    "write": "Write 20,000 walls with property sets",
}


def secs(v):
    if v is None:
        return "timeout"
    return f"{v * 1000:.0f} ms" if v < 1 else f"{v:.2f} s"


def mem(v):
    return "-" if v is None else f"{v:,.0f} MB"


def ratio(a, b):
    if a is None or b is None or b <= 0:
        return "-"
    r = a / b
    return f"{r:,.0f}×" if r >= 10 else f"{r:.1f}×"


def speed(a, b):
    """How ifcnext compares, in words: '12× faster', '1.1× slower' or 'as fast' (within 5 %)."""
    if a is None or b is None or b <= 0 or a <= 0:
        return "-"
    if max(a, b) / min(a, b) < 1.05:
        return "as fast"
    return f"**{ratio(a, b)} faster**" if a >= b else f"{ratio(b, a)} slower"


def rows(data):
    return {(r["task"], r["model"]): r for r in data["runs"]}


def verdict(task, a, b):
    """Do two libraries give the same answer? (computed here, from the stored results)"""
    if "timeout_s" in a or "timeout_s" in b:
        return "-"
    if task == "open":
        return "yes" if a["schema"].upper() == b["schema"].upper() else "no"
    if task == "geometry":
        return "yes (products)" if a["products"] == b["products"] else f"no: {a['products']:,} vs {b['products']:,} products ²"
    if task == "props" and a["elements"] == b["elements"] and a["properties"] != b["properties"]:
        d = a["properties"] - b["properties"]
        return f"yes, +{d} predefined ¹" if d > 0 else f"no ({d})"
    return "yes" if a == b else "no"


def table(data, other, other_label, extra=(), child_geometry=False):
    out = [f"| Task | Model | {other_label} | ifcnext | ifcnext is | Same answer |",
           "|---|---|---:|---:|---:|:---:|"]
    for r in data["runs"]:
        o, n = r["results"].get(other), r["results"].get("ifcnext")
        if not o or not n:
            continue
        agree = verdict(r["task"], o["result"], n["result"])
        # from Node, `ifcnext convert` runs in a child process the harness does not measure
        n_mem = "-" if child_geometry and r["task"] == "geometry" else mem(n["mem_mb"])
        out.append(f"| {TASKS.get(r['task'], r['task'])} | {r['model']} | {secs(o['seconds'])} · {mem(o['mem_mb'])} | "
                   f"{secs(n['seconds'])} · {n_mem} | {speed(o['seconds'], n['seconds'])} | {agree} |")
        for name in extra:
            if name in r["results"] and r["task"] in ("open", "geometry"):
                v = r["results"][name]
                out.append(f"| ↳ {name} | | | {secs(v['seconds'])} | | |")
    return "\n".join(out)


def difference(task, other, ours):
    """What another library answers differently, or "" where the answers are the same."""
    if verdict(task, other, ours) in ("yes", "yes (products)"):
        return ""
    if task == "geometry":
        return f"{other['products']:,} products"
    if task == "props":
        return f"{other['properties']:,} properties"
    if task == "query":
        return f"{other['rows']:,} rows"
    return "differs"


def public_table():
    """The four libraries side by side. The time of ifcnext is the slower one of Python and Node.js."""
    py, nd = rows(PUBLIC_PY), rows(PUBLIC_NODE)
    out = ["| Task | Model | IfcOpenShell | IFClite | web-ifc | ifcnext | ifcnext is |",
           "|---|---|---:|---:|---:|---:|---:|"]
    for (task, model), n in nd.items():
        p = py[(task, model)]["results"]
        n = n["results"]
        ours = max(p["ifcnext"], n["ifcnext"], key=lambda v: v["seconds"])
        cells, best = [], None
        for v, reference in ((p["ifcopenshell"], p["ifcnext"]), (n["ifclite"], n["ifcnext"]), (n["webifc"], n["ifcnext"])):
            d = difference(task, v["result"], reference["result"])
            cells.append(secs(v["seconds"]) + (f"<br>{d}" if d else ""))
            if v["seconds"] is not None:
                best = min(best or v["seconds"], v["seconds"])
        own = f"<br>{ours['result']['products']:,} products" if task == "geometry" else ""
        if task == "props":
            own = f"<br>{ours['result']['properties']:,} properties"
        out.append(f"| {TASKS[task]} | {model} | {' | '.join(cells)} | {secs(ours['seconds'])}{own} | {speed(best, ours['seconds'])} |")
    return "\n".join(out)


def public_memory():
    """Peak memory of the heaviest task, triangulation, where every library was measured in the same way."""
    py, nd = rows(PUBLIC_PY), rows(PUBLIC_NODE)
    out = ["| Triangulate every product | IfcOpenShell | IFClite | web-ifc | ifcnext |", "|---|---:|---:|---:|---:|"]
    for (task, model), n in nd.items():
        if task == "geometry":
            p = py[(task, model)]["results"]
            out.append(f"| {model} | {mem(p['ifcopenshell']['mem_mb'])} | {mem(n['results']['ifclite']['mem_mb'])} | "
                       f"{mem(n['results']['webifc']['mem_mb'])} | {mem(p['ifcnext']['mem_mb'])} |")
    return "\n".join(out)


# ------------------------------------------------------------------ README

README_MODEL = "rac_advanced_sample_project.ifc"


def four(task, model):
    """Seconds of IfcOpenShell, IFClite, web-ifc and ifcnext (the slower one of Python and Node.js)."""
    p, n = (rows(d)[(task, model)]["results"] for d in (PUBLIC_PY, PUBLIC_NODE))
    return [p["ifcopenshell"]["seconds"], n["ifclite"]["seconds"], n["webifc"]["seconds"], max(p["ifcnext"]["seconds"], n["ifcnext"]["seconds"])]


def readme_tables():
    pv, nv, m = PUBLIC_PY["versions"], PUBLIC_NODE["versions"], PUBLIC_PY["machine"]
    libs = f"IfcOpenShell {pv['ifcopenshell'].split('.post')[0]} | IFClite {nv['@ifc-lite/sdk']} | web-ifc {nv['web-ifc']} | **ifcnext** | ifcnext is"
    line = lambda name, v: f"| {name} | {' | '.join(secs(x) for x in v[:3])} | **{secs(v[3])}** | {speed(min(v[:3]), v[3]).strip('*')} |"  # noqa: E731
    write = next(r["model"] for r in PUBLIC_PY["runs"] if r["task"] == "write")
    names = {"open": "Open", "count": "Count 12 classes", "props": "All properties", "query": "Filtered query", "geometry": "Geometry"}
    out = [f"| Revit sample project, {PUBLIC_PY['models'][README_MODEL]['mb'] * 2**20 / 1e6:.0f} MB | {libs} |", "|---|--:|--:|--:|--:|--:|"]
    out += [line(label, four(task, README_MODEL)) for task, label in names.items()]
    out += [line("Write 20,000 walls", four("write", write)), "", "Geometry of every product, on six public models:", "",
            f"| Model | {libs} |", "|---|--:|--:|--:|--:|--:|"]
    out += [line(f"{k} ({v['mb'] * 2**20 / 1e6:.0f} MB)", four("geometry", k)) for k, v in PUBLIC_PY["models"].items()]
    out += ["", "\"ifcnext is\" compares with the fastest of the other three.", f"Median of {PUBLIC_PY['repeat']} fresh processes on cloud {m['os'].split()[0]} with {m['cores']} cores, "
            f"{PUBLIC_DATE}, ifcnext {PUBLIC_COMMIT}."]
    return "\n".join(out)


def update_readme():
    path, start, end = ROOT / "README.md", "<!-- benchmark: written by bench/compare/report.py -->", "<!-- /benchmark -->"
    text = path.read_text(encoding="utf-8")
    before, rest = text.split(start)
    path.write_text(before + start + "\n" + readme_tables() + "\n" + end + rest.split(end)[1], encoding="utf-8")


# ------------------------------------------------------------------ chart (static SVG for the README)

IFCNEXT, IFCLITE = ("ifcnext", "#257de0", "#338ced"), ("IFClite", "#00b894", "#00a888")
IFCOPENSHELL, WEBIFC = ("IfcOpenShell", "#f47230", "#e76624"), ("web-ifc", "#7c4dbd", "#9a6fe0")


def chart(model, python, node, libs):
    """Horizontal bars, log time axis, one group per task, one bar per library.

    With web-ifc, ifcnext has the slower time of Python and Node.js, as in the tables of the public models."""
    py, nd = rows(python), rows(node)
    groups = []
    for task in ("open", "count", "props", "query", "geometry", "write"):
        key = (task, model) if task != "write" else (task, next(k[1] for k in py if k[0] == "write"))
        p, n = py.get(key), nd.get(key)
        if not p or not n:
            continue
        ours = [r["results"]["ifcnext"]["seconds"] for r in ((p, n) if WEBIFC in libs else (n,))]
        vals = {"ifcnext": max(ours), "IFClite": n["results"]["ifclite"]["seconds"],
                "IfcOpenShell": p["results"]["ifcopenshell"]["seconds"], "web-ifc": n["results"].get("webifc", {}).get("seconds")}
        groups.append((TASKS[task], vals))
    lo, hi = -3, 3  # 1 ms .. 1000 s
    W, left, right, top = 1000, 300, 150, 120
    bar, gap, ggap = 14, 4, 26
    group = len(libs) * (bar + gap) - gap
    plot_w = W - left - right
    H = top + len(groups) * (group + ggap) + 56

    def x(v):
        v = min(max(v, 10 ** lo), 10 ** hi)
        return left + (math.log10(v) - lo) / (hi - lo) * plot_w

    s = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {H}" width="{W}" height="{H}" font-family="Segoe UI, -apple-system, Helvetica, Arial, sans-serif">',
         f"<title>Benchmark: {' vs '.join(name for name, _, _ in libs)} on {model} (median wall time, log scale, lower is better)</title>",
         "<style>.bg{fill:#ffffff}.t1{fill:#191919}.t2{fill:#666666}.grid{stroke:#e5e5e5}"
         + "".join(f".s{i}{{fill:{c}}}" for i, (_, c, _) in enumerate(libs))
         + "@media (prefers-color-scheme: dark){.bg{fill:#191919}.t1{fill:#efefef}.t2{fill:#9c9c9c}.grid{stroke:#333333}"
         + "".join(f".s{i}{{fill:{d}}}" for i, (_, _, d) in enumerate(libs)) + "}</style>",
         f'<rect class="bg" width="{W}" height="{H}" rx="14"/>',
         f'<text class="t1" x="28" y="40" font-size="20" font-weight="700">Same tasks, same file: {model}</text>',
         '<text class="t2" x="28" y="64" font-size="14">median wall time per task, log scale: shorter is faster. Each run is a fresh process.</text>']
    # legend (always present for >= 2 series)
    lx = 28
    for i, (name, _, _) in enumerate(libs):
        s.append(f'<rect class="s{i}" x="{lx + i * 110}" y="80" width="12" height="12" rx="3"/><text class="t1" x="{lx + i * 110 + 18}" y="91" font-size="13">{name}</text>')
    # grid
    ticks = {-3: "1 ms", -2: "10 ms", -1: "0.1 s", 0: "1 s", 1: "10 s", 2: "100 s", 3: "1000 s"}
    gy0, gy1 = top - 8, H - 44
    for e, lab in ticks.items():
        xx = x(10 ** e)
        s.append(f'<line class="grid" x1="{xx:.1f}" y1="{gy0}" x2="{xx:.1f}" y2="{gy1}" stroke-width="1"/>')
        s.append(f'<text class="t2" x="{xx:.1f}" y="{gy1 + 20}" font-size="12" text-anchor="middle">{lab}</text>')
    y = top
    for label, vals in groups:
        s.append(f'<text class="t1" x="28" y="{y + group / 2 + 5}" font-size="14" font-weight="600">{label}</text>')
        fastest = min(v for v in vals.values() if v)
        for i, (name, _, _) in enumerate(libs):
            v = vals[name]
            yy = y + i * (bar + gap)
            if v is None:
                s.append(f'<text class="t2" x="{left + 4}" y="{yy + bar - 3}" font-size="12">timeout</text>')
                continue
            w = max(4.0, x(v) - left)
            s.append(f'<path class="s{i}" d="M{left},{yy} h{w - 4:.1f} a4,4 0 0 1 4,4 v{bar - 8} a4,4 0 0 1 -4,4 h-{w - 4:.1f} z"><title>{name}: {secs(v)}</title></path>')
            note = secs(v) + ("" if name == "ifcnext" else f"  ({ratio(v, vals['ifcnext'])})")
            s.append(f'<text class="t2" x="{left + w + 6:.1f}" y="{yy + bar - 3}" font-size="12">{note}</text>')
        y += group + ggap
    s.append("</svg>")
    return "\n".join(s)


# ------------------------------------------------------------------ features (documented, not measured)

FEATURES = """| | IfcOpenShell | IFClite | web-ifc | ifcnext |
|---|---|---|---|---|
| **Core language** | C++ (OpenCASCADE / CGAL) | Rust → WASM + TypeScript | C++ → WASM + TypeScript | Rust (no geometry library) |
| **Use it from** | Python, C++ | JavaScript / TypeScript (browser, Node), Rust crates, Python geometry wheel | JavaScript / TypeScript (browser, Node), C++ | **12 languages** on one C ABI: Python, JS/TS, C#, Java, Kotlin, Go, Rust, C, C++, Swift, Ruby, PHP |
| **Schemas** | IFC2X3, IFC4, IFC4X3 (+ any EXPRESS) | IFC2X3, IFC4, IFC4X3, IFC5 (IFCX) | IFC2X3, IFC4, IFC4X3 | IFC2X3, IFC4, IFC4X3 (schema-agnostic reader) |
| **Files larger than RAM** | no (whole model in memory) | desktop / native path for 500 MB+ | no (whole model in memory) | **yes**: memory-mapped, saved index, tested on 35 GB |
| **Query by type / storey / property** | yes (`ifcopenshell.util`, selectors) | yes (query builder, SQL via DuckDB) | by type and by id; `properties` helper for the spatial tree and the sets of one element | yes (filters, group, sum) |
| **Predefined property sets** (`IfcDoorPanelProperties`, ...) | yes | yes (measured) | as raw entities (measured) | yes (measured) |
| **Geometry** | OpenCASCADE / CGAL kernels | exact-arithmetic CSG | own C++ kernel, one thread in Node.js (a multi-threaded WASM build for browsers) | own kernel, BSP booleans, parallel |
| **Geometry export** | OBJ, glTF, DAE, STEP, IGES, SVG, XML, HDF5 | glTF/GLB, OBJ, IFC, Parquet, IFCX, USD, 3dm, CityJSON, ... | none built in (meshes in memory) | GLB, glTF, OBJ, STL, USD |
| **2D drawings** | yes (SVG plans / sections) | yes (`@ifc-lite/drawing-2d`) | no | no (planned) |
| **Create new IFC** | yes (full schema, `ifcopenshell.api`) | yes (`@ifc-lite/create`, 29 element types) | yes, entity by entity (`WriteLine`) | yes (writer: elements from meshes / extrusions, psets, quantities) |
| **Edit an existing IFC** | yes (full) | yes (properties, attributes) | yes, entity by entity | yes (attributes, properties, quantities, deleting elements, adding elements to existing storeys; out-of-core, untouched entities copied byte for byte) |
| **Validation** | EXPRESS rules, where-rules | structural checks, IDS | no | syntax, duplicate ids, dangling references, schema and WHERE rules (IFC4, IFC4X3), IDS 1.0, own rules |
| **IDS / BCF / clash / diff / merge** | yes (IfcTester, bcf, IfcClash, IfcDiff, IfcPatch) | yes | no | IDS, clash (hard, clearance, duplicates), merge; no BCF or diff |
| **CLI** | IfcConvert, ifcpatch, ... | `ifc-lite` (40+ commands) | no | `ifcnext` (info, validate, query, elements, tree, props, convert, clash, write, create, edit, merge, serve, mcp) |
| **HTTP API** | no | yes (server) | no | yes (`ifcnext serve`, token auth) |
| **MCP server for AI agents** | no official one | yes | no | yes |
| **Viewer** | Blender add-on (Bonsai) | WebGPU browser viewer | That Open viewers, built on it | WebGL browser viewer (`bindings/web`, WASM) |
| **License** | LGPL-3.0 | MPL-2.0 | MPL-2.0 | LGPL-3.0-or-later |"""


def public_section():
    pv, nv, m = PUBLIC_PY["versions"], PUBLIC_NODE["versions"], PUBLIC_PY["machine"]
    return [
        "## On public models, with web-ifc", "",
        "The same tasks on six files that everybody can download, with [web-ifc](https://github.com/ThatOpen/engine_web-ifc)",
        "as a fourth library: the C++ and WASM engine below the That Open viewers. `rac_advanced_sample_project.ifc` is the",
        "Revit sample project of Autodesk, and `dental_clinic.ifc` and `duplex.ifc` come from Revit too. This is another machine",
        "than that of the tables below, and newer versions: compare the libraries within one table, not the tables.", "",
        f"- **Machine:** cloud {m['os'].split()[0]}, {m['cores']} cores, {m['ram_gb']} GB RAM",
        f"- **Versions:** ifcnext {pv['ifcnext']} ({PUBLIC_COMMIT}) · IfcOpenShell {pv['ifcopenshell']} (Python {m['python']}) · web-ifc {nv['web-ifc']} · "
        f"IFClite `@ifc-lite/sdk` {nv['@ifc-lite/sdk']}, `@ifc-lite/geometry` {nv['@ifc-lite/geometry']}, `@ifc-lite/create` {nv['@ifc-lite/create']} (Node {nv['node']})",
        f"- **Runs:** median of {PUBLIC_PY['repeat']}, each in a fresh process that parses the file; ifcnext may not save an index (IfcOpenShell geometry: 1 run)",
        "- **Time of ifcnext:** the slower one of its Python and Node.js runs. **ifcnext is:** against the fastest of the other three", "",
        "![benchmark on a public model](../docs/assets/benchmark-public.svg)", "",
        public_table(), "",
        "Where nothing is said, all answers are the same. Peak memory added by the task:", "",
        public_memory(), "",
        "- **web-ifc** runs on one thread in Node.js, and so does IFClite; ifcnext and IfcOpenShell use all cores for geometry.",
        "  With one thread, `ifcnext convert` takes " + ", ".join(
            f"{secs(r['results']['ifcnext 1 thread']['seconds'])} ({r['model']})" for r in PUBLIC_PY["runs"] if r["task"] == "geometry") + ".",
        "- web-ifc is an engine without calls for property sets of many elements or for filters. `node_compare.mjs` walks the relations once",
        "  with `GetLine`, which is much faster than `properties.getPropertySets` for each element.",
        "- Products that differ: IfcOpenShell also counts 65 of schependomlaan.ifc for which it returns no triangle, and IFClite also",
        "  meshes 10 element types of C20-Institute-Var-2.ifc (`IfcWallType`, `IfcDoorType`, ...). All other counts are equal.",
        "- Compiling the WASM module of web-ifc and loading the packages is not timed.",
        "", "To repeat it:", "",
        "```sh",
        "cd bench/compare && npm install --ignore-scripts && python fetch_models.py",
        "python compare.py --plans-only --models models/*.ifc --out plans.json",
        "python compare.py --models models/*.ifc --tasks open,count,props,query,geometry,write --repeat 5 --out results-public.json",
        "node node_compare.mjs --plans plans.json --repeat 5 --out results-node-public.json",
        "python report.py",
        "```", ""]


def main():
    pv, nv = PY["versions"], NODE["versions"]
    m = PY["machine"]
    models = PY.get("models", {})
    lines = [
        "# ifcnext vs IfcOpenShell vs IFClite vs web-ifc",
        "",
        "Measured with the scripts in [`bench/compare/`](compare/), on real models. Every number is the median of",
        "fresh-process runs, and the answers are compared, not only the times. Regenerate with `python bench/compare/report.py`.",
        "",
        *public_section(),
        "## On Revit models, with IfcOpenShell and IFClite", "",
        f"Older numbers, of ifcnext {pv['ifcnext']}, from a desktop with 20 threads. The two Revit models are not public, so they",
        "were not measured again with the versions above.", "",
        f"- **Machine:** {m['os']}, {m['cpu']}, {m['cores']} cores / {m['threads']} threads, {m['ram_gb']} GB RAM, NVMe SSD",
        f"- **Versions:** ifcnext {pv['ifcnext']} · IfcOpenShell {pv['ifcopenshell']} (Python {m['python']}) · "
        f"IFClite `@ifc-lite/sdk` {nv['@ifc-lite/sdk']}, `@ifc-lite/geometry` {nv['@ifc-lite/geometry']}, `@ifc-lite/create` {nv['@ifc-lite/create']} (Node {nv['node']})",
        f"- **Runs:** median of {PY['repeat']} (IfcOpenShell geometry: 1 run, it takes minutes)",
    ]
    # results.json / results-node.json may keep, for the other library, its fastest of several sessions
    sessions = PY.get("competitor_sessions"), NODE.get("competitor_sessions")
    if any(sessions):
        lines.append(
            "- **Sessions:** the times of IfcOpenShell and IFClite varied by up to 3× from one session to another on "
            "this machine, while those of ifcnext did not, so each of their numbers is their fastest over "
            f"{len(sessions[0] or [1])} (IfcOpenShell) and {len(sessions[1] or [1])} (IFClite) sessions. "
            "That favours them: the ratios are the smallest measured. Their 2026-12-08 session measured a "
            "synthetic_20000.ifc made by an earlier generator (880,015 entities, the same products and triangles); "
            "the answers compared are those on the file above.")
    lines += [
        "",
        "| Model | Size | Entities | Kind |",
        "|---|---:|---:|---|",
    ]
    revit_note = ("The two Revit models are Autodesk Revit sample projects exported to IFC. They are not redistributed in this repository, so `bench/compare/` needs your own copies of them.")
    kinds = {"MyHouseRCP.ifc": "Revit architecture sample", "RME_basic_sample_project.ifc": "Revit MEP sample (ducts, pipes, fittings)",
             "synthetic_20000.ifc": "generated: 20,000 cells, 40,000 openings (`cargo run --release --example gen`)"}
    for name, v in models.items():
        lines.append(f"| {name} | {v['mb']} MB | {v['entities'] or '-':,} | {kinds.get(name, '')} |")
    lines += ["", revit_note, "", "![benchmark](../docs/assets/benchmark.svg)", "",
              "### In Python: ifcnext vs IfcOpenShell", "",
              "Both from Python (`ifcopenshell` and the `ifcnext` Python SDK), time · peak private memory added by the task.", "",
              table(PY, "ifcopenshell", "IfcOpenShell", extra=("ifcnext 1 thread", "ifcopenshell 1 thread")), "",
              "### In Node.js: ifcnext vs IFClite", "",
              "Both from Node.js (`@ifc-lite/sdk` headless + `@ifc-lite/geometry` + `@ifc-lite/create`, and the `ifcnext` Node SDK).", "",
              table(NODE, "ifclite", "IFClite", child_geometry=True), "",
              "## How each task is done", "",
              "| Task | IfcOpenShell | IFClite | ifcnext |",
              "|---|---|---|---|",
              "| Open + parse | `ifcopenshell.open` | `openModel(bytes)` (file read included) | `ifcnext.open(path).info()` |",
              "| Count | `by_type(cls, include_subtypes=False)` | `query().byType(cls)`, exact class kept | `count(types=[cls])` |",
              "| Properties | `util.element.get_psets` (occurrence + type, quantities) | `properties` + `quantities` + `typeProperties` | `elements(select=['props'])` |",
              "| Query | `get_container` + `get_psets` | `containedIn` + `property` | `elements(where=['container=…', 'Pset.Prop?'])` |",
              "| Geometry | `geom.iterator`, world coords, all cores (and 1) | `GeometryProcessor.process` (WASM) | `ifcnext convert` to GLB, all cores (and `-j 1`) |",
              "| Write | low-level `create_entity` (the fast path) + `write` | `IfcCreator.addIfcWall` + `addIfcPropertySet` + `toIfc` | writer `element` op with an extrusion and a pset |",
              "",
              "## Notes on the answers", "",
              "- ¹ **Properties:** IfcOpenShell also returns the attributes of predefined property sets",
              "  (`IfcDoorPanelProperties`: `PanelOperation`, `PanelPosition`) as properties. ifcnext and IFClite list",
              "  only `IfcPropertySet` and `IfcElementQuantity` values. Checked per element: every difference",
              "  (2 on MyHouseRCP, 248 = 124 doors × 2 on RME) is one of these; all other properties are identical.",
              "- **Geometry:** IFClite also meshes `IfcOpeningElement`s; they are left out of its product and",
              "  triangle counts (its time includes them). On the real models the three then triangulate the same products; triangle",
              "  counts differ by design (different boolean kernels and curve segmentation), so only the product",
              "  count is compared. ifcnext geometry time includes writing the GLB file; the others keep meshes in memory.",
              "  ifcnext geometry memory is that of the `ifcnext` process (measured from Python; the Node harness",
              "  does not measure the child process, hence \"-\").",
              "- ² **Synthetic model, IFClite:** the file measured here was not valid STEP: the generator wrote the direction",
              "  of the 20,000 `IfcSlab` extrusions inline instead of as an entity of its own. IfcOpenShell and ifcnext read it",
              "  all the same; IFClite left those slabs out. The generator is fixed (2026-12-20), and on the corrected file",
              "  IFClite meshes all 80,000 products, with the same 4,240,000 triangles as ifcnext. The times in this row",
              "  are still those of the old file.",
              "- **Write:** each library reads the files written by the others (cross-read in the JSON results).",
              "- **Memory** is the peak private memory added by the task, on top of the loaded runtime.",
              "",
              "## Features", "",
              "From each project's documentation (December 2026) and, where marked, from these measurements.", "",
              FEATURES, "",
              "In short: **IfcOpenShell** is the most complete toolkit (editing, validation, drawings, every schema);",
              "**IFClite** is the most complete for the web (viewer, browser-first SDK, many exports);",
              "**web-ifc** is the lean engine of the That Open viewers in the browser;",
              "**ifcnext** focuses on speed, very large files and reaching every language and AI agent",
              "through one small C ABI; it edits attributes, properties and quantities, deletes and adds elements, checks IDS and finds clashes, but does not draw plans or handle BCF.", ""]
    (ROOT / "bench" / "COMPARISON.md").write_text("\n".join(lines), encoding="utf-8")
    main_model = "RME_basic_sample_project.ifc" if "RME_basic_sample_project.ifc" in models else next(iter(models))
    (ROOT / "docs" / "assets" / "benchmark.svg").write_text(chart(main_model, PY, NODE, [IFCNEXT, IFCLITE, IFCOPENSHELL]), encoding="utf-8")
    (ROOT / "docs" / "assets" / "benchmark-public.svg").write_text(
        chart(README_MODEL, PUBLIC_PY, PUBLIC_NODE, [IFCNEXT, WEBIFC, IFCLITE, IFCOPENSHELL]), encoding="utf-8")
    update_readme()
    print("wrote bench/COMPARISON.md, the tables of README.md, docs/assets/benchmark.svg and docs/assets/benchmark-public.svg")


if __name__ == "__main__":
    main()
