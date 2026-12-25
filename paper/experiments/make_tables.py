"""Tables, figures and the numbers in the text, all from paper/data. Run it after the experiments, then build the PDF.

    python make_tables.py
"""
import csv
import gzip
import json
import statistics
from collections import Counter

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt  # noqa: E402
import numpy as np  # noqa: E402

from common import DATA  # noqa: E402

FIG = DATA.parent / "figures"
FIG.mkdir(exist_ok=True)
load = lambda name: json.loads((DATA / name).read_text(encoding="utf-8"))
SCALE = {k: load(f"scale_{k}.json") for k in ("1gb", "10gb", "34gb")}
LIBS, KERN, ANA, OPS = load("libraries.json"), load("kernels.json"), load("analytic.json"), load("operations.json")
FILES, FUZZ, REPO = load("corpus_files.json"), load("fuzz.json"), load("repository.json")
DIFF = load("disagreements.json")
with gzip.open(DATA / "corpus_products.csv.gz", "rt", encoding="utf-8") as h:
    PAIRS = list(csv.DictReader(h))
RUN = {(r["model"], r["task"], r["name"]): r for r in LIBS["runs"]}
MODELS = ["Schependomlaan.ifc", "Utilities.ifc", "AdvancedProject.ifc", "BasicHouse.ifc", "syn20k.ifc"]
REAL = MODELS[:4]
NAME = {"Schependomlaan.ifc": "Schependomlaan", "Utilities.ifc": "Utilities", "AdvancedProject.ifc": "Advanced Project", "BasicHouse.ifc": "Basic House", "syn20k.ifc": "Synthetic"}
N = {}  # macros used in the text


# --- text helpers ---------------------------------------------------------------------------------
def t(s):
    """A time with three significant digits and a readable unit."""
    if s is None:
        return "--"
    if s < 0.9995:
        ms = s * 1000
        return f"{ms:.0f}\\,ms" if ms >= 99.5 else f"{ms:.1f}\\,ms" if ms >= 0.995 else f"{ms:.2f}\\,ms"
    return f"{s:.2f}\\,s" if s < 9.995 else f"{s:.1f}\\,s" if s < 99.95 else i(s) + "\\,s"


def i(n):
    return f"{n:,.0f}".replace(",", "{,}")


def mb(x):
    return i(x) if x >= 10 else f"{x:.1f}"


def ratio(x):
    return f"{x:.0f}" if x >= 10 else f"{x:.1f}"


def table(name, cols, head, rows, caption, small="\\small"):
    body = "\n".join(r if r.startswith(r"\midrule") or r.endswith(r"\\") else r + r" \\" for r in rows)
    (DATA / f"tab_{name}.tex").write_text(
        f"\\begin{{table}}[t]\n\\centering{small}\n\\caption{{{caption}}}\\label{{tab:{name}}}\n\\begin{{tabular}}{{@{{}}{cols}@{{}}}}\n\\toprule\n{head} \\\\ \\midrule\n{body}\n\\bottomrule\n\\end{{tabular}}\n\\end{{table}}\n",
        encoding="utf-8")


# --- models ---------------------------------------------------------------------------------------
SRC = {"Schependomlaan.ifc": ("IFC2X3", "apartment building, ArchiCAD", "CC BY 4.0"), "Utilities.ifc": ("IFC2X3", "utility connections", "CC BY 4.0"),
       "AdvancedProject.ifc": ("IFC2X3", "office building, Revit", "MIT"), "BasicHouse.ifc": ("IFC2X3", "detached house, Revit", "MIT"), "syn20k.ifc": ("IFC4", "generated, 20,000 cells", "in the repository")}
rows = []
for m in MODELS:
    d, g, s = LIBS["models"][m], RUN[m, "geometry", "ifcnext cold"]["result"], SRC[m]
    schema = RUN[m, "open", "ifcnext cold"]["result"]["schema"]
    rows.append(f"{NAME[m]} & {s[1]} & {schema} & {d['bytes'] / 1e6:.1f} & {i(d['entities'])} & {i(g['products'])} & {i(g['triangles'])} & {s[2]}")
rows.append(r"\midrule")
for k, label in (("1gb", "Synthetic 1.1 GB"), ("10gb", "Synthetic 11 GB"), ("34gb", "Synthetic 36 GB")):
    d = SCALE[k]
    rows.append(f"{label} & generated, {i(d['cells'])} cells & IFC4 & {i(d['bytes'] / 1e6)} & {i(d['entities'])} & {i(4 * d['cells'])} & -- & in the repository")
table("models", "lllrrrrl", "Model & Content & Schema & MB & Entities & Products & Triangles & License", rows,
      r"Models. Products and triangles are those meshed by \nx{}, without spaces and openings. For the three largest files the number of products follows from the generator.", "\\footnotesize\\setlength{\\tabcolsep}{4pt}")

# --- scaling --------------------------------------------------------------------------------------
STEPS = [("scan", "Scan, nothing saved"), ("validate_scan", "Check of references, no index"), ("first_open", "First open, index saved"), ("reopen", "Reopen"), ("by_id", "One entity by number"),
         ("count", "Count of walls"), ("group", "Group by type"), ("filter", "Filter by name, first five"), ("validate_index", "Check of references, with index")]
rows = []
for key, label in STEPS:
    r = [SCALE[k]["steps"][key] for k in SCALE]
    rows.append(f"{label} & " + " & ".join(t(x["median_s"]) for x in r) + " & " + " & ".join(mb(x["mb"]) for x in r))
sz = [SCALE[k]["bytes"] / 1e9 for k in SCALE]
rows += [r"\midrule", "Entities (million) & " + " & ".join(f"{SCALE[k]['entities'] / 1e6:.1f}" for k in SCALE) + " & & &",
         "Index on disk (MB) & " + " & ".join(i(SCALE[k]["index_bytes"] / 1e6) for k in SCALE) + " & & &"]
table("scale", "lrrrrrr", r" & \multicolumn{3}{c}{Time, median} & \multicolumn{3}{c}{Private memory (MB)} \\ \cmidrule(lr){2-4}\cmidrule(l){5-7}" + "\nStep & " + " & ".join([f"{x:.1f}\\,GB" for x in sz] * 2), rows,
      f"Cost of each step by file size. {len(SCALE['1gb']['steps']['scan']['all_s'])}, {len(SCALE['10gb']['steps']['scan']['all_s'])} and {len(SCALE['34gb']['steps']['scan']['all_s'])} runs.")
one, ten, big = SCALE["1gb"], SCALE["10gb"], SCALE["34gb"]
st = lambda d, k: d["steps"][k]
N.update(BigGB=f"{big['bytes'] / 1e9:.0f}", BigEntM=i(big["entities"] / 1e6), BigFirst=t(st(big, "first_open")["median_s"]), BigReopen=t(st(big, "reopen")["median_s"]),
         BigRate=f"{big['bytes'] / 1e9 / st(big, 'scan')['median_s']:.2f}", BigScanMB=i(st(big, "scan")["mb"]), BigIdxBPE=f"{big['index_bytes'] / big['entities']:.1f}", OneIdxMB=i(one['index_bytes'] / 1e6), BigBPE=f"{st(big, 'scan')['mb'] * 2**20 / big['entities']:.1f}",
         OneScan=t(st(one, "scan")["median_s"]), OneRate=f"{one['bytes'] / 1e9 / st(one, 'scan')['median_s']:.1f}", OneReopen=t(st(one, "reopen")["median_s"]), OneScanMB=i(st(one, "scan")["mb"]),
         TenReopen=t(st(ten, "reopen")["median_s"]), TenScanMB=i(st(ten, "scan")["mb"]), RepBig=str(len(st(big, "scan")["all_s"])),
         ReopenMB=str(int(np.ceil(max(st(d, k)["mb"] for d in SCALE.values() for k in ("reopen", "by_id", "count", "group"))))))

# --- libraries ------------------------------------------------------------------------------------
COLS = ["ifcopenshell", "ifclite", "ifcnext cold", "ifcnext warm"]
TASKS = [("open", "Open"), ("count", "Count"), ("props", "Properties"), ("query", "Query"), ("geometry", "Geometry")]
rows = []
for m in MODELS:
    rows += [r"\midrule"] if m != MODELS[0] else []
    for n, (k, label) in enumerate(TASKS):
        r = [RUN[m, k, c] for c in COLS]
        x = r[0]["result"]
        ans = {"open": lambda q: q["schema"], "count": lambda q: i(sum(v for v in q.values() if isinstance(v, int))), "props": lambda q: i(q["properties"]), "query": lambda q: i(q["rows"]), "geometry": lambda q: i(q["products"])}[k]
        answers = [ans(q["result"]) for q in r[:3]]
        shown = answers[0] if len(set(answers)) == 1 else " / ".join(answers)
        rows.append(f"{NAME[m] if n == 0 else ''} & {label} & " + " & ".join(t(q["median_s"]) for q in r) + " & " + " & ".join(mb(q["mb"]) for q in r[:3]) + f" & {shown}")
table("libs", "llrrrrrrrl", r" & & \multicolumn{4}{c}{Time, median} & \multicolumn{3}{c}{Memory (MB)} & \\ \cmidrule(lr){3-6}\cmidrule(lr){7-9}" + "\nModel & Task & IOS & Lite & NX cold & NX warm & IOS & Lite & NX & Answer", rows,
      r"IfcOpenShell (IOS) and IFClite (Lite) against \nx{} (NX) through its Python package. The answer is the schema, the number of elements counted, properties read, rows found and products meshed. Three values are given in the order of the libraries where they differ.",
      "\\scriptsize\\setlength{\\tabcolsep}{3.5pt}")
sp = lambda k, a, b, ms=MODELS: [RUN[m, k, a]["median_s"] / RUN[m, k, b]["median_s"] for m in ms]


def span(key, xs):
    N[key + "Min"], N[key + "Max"] = ratio(min(xs)), ratio(max(xs))


span("Open", sp("open", "ifcopenshell", "ifcnext cold", REAL))
span("OpenLite", sp("open", "ifclite", "ifcnext cold", REAL))
span("Geo", sp("geometry", "ifcopenshell", "ifcnext cold", REAL))
span("GeoLite", sp("geometry", "ifclite", "ifcnext cold", REAL))
span("Props", sp("props", "ifcopenshell", "ifcnext cold", [m for m in REAL if m != "Utilities.ifc"]))
span("OneT", sp("open", "ifcopenshell", "ifcnext 1 thread", REAL))
span("MemOpen", [RUN[m, "open", "ifcopenshell"]["mb"] / RUN[m, "open", "ifcnext cold"]["mb"] for m in REAL])
N["WarmOpenMax"] = t(np.ceil(max(RUN[m, "open", "ifcnext warm"]["median_s"] for m in MODELS) * 1e3) / 1e3).replace(".00", "").replace(".0", "")
span("IosMem", [RUN[m, "open", "ifcopenshell"]["mb"] * 2**20 / LIBS["models"][m]["bytes"] for m in MODELS])
N["PropsDiffPct"] = f"{max(RUN[m, 'props', 'ifcopenshell']['result']['properties'] / max(1, RUN[m, 'props', 'ifcnext cold']['result']['properties']) - 1 for m in REAL if m != 'Utilities.ifc') * 100:.1f}"
N["SchepExtra"] = str(RUN["Schependomlaan.ifc", "geometry", "ifcopenshell"]["result"]["products"] - RUN["Schependomlaan.ifc", "geometry", "ifcnext cold"]["result"]["products"])
N["RepLib"] = "five"
w = {c: RUN["20000 walls", "write", c] for c in ("ifcopenshell", "ifclite", "ifcnext cold", "ifcnext node cold")}
label = {"ifcopenshell": "IfcOpenShell (Python)", "ifclite": "IFClite (Node.js)", "ifcnext cold": r"\nx{} (Python)", "ifcnext node cold": r"\nx{} (Node.js)"}
table("write", "lrrr", "Library & Time, median & Memory (MB) & File (MB)", [f"{label[c]} & {t(r['median_s'])} & {mb(r['mb'])} & {LIBS['write_files'][c]['bytes'] / 1e6:.1f}" for c, r in w.items()],
      r"Creating a file with \num{20000} walls. Five runs.")

# --- kernels --------------------------------------------------------------------------------------
KN = [("opencascade", "Open CASCADE"), ("cgal", "CGAL"), ("cgal-simple", "CGAL simple"), ("hybrid-cgal-simple-opencascade", "Hybrid")]
kr = {(r["model"], r["kernel"]): r for r in KERN}
rows = []
for m in MODELS:
    c = []
    for k, _ in KN:
        r = kr[m, k]
        c.append("failed" if "error" in r and "timeout" not in r["error"] else "over 900\\,s" if "error" in r else t(r["seconds"]) + ("" if r["products"] == kr[m, "opencascade"].get("products") else f" ({i(r['products'])})"))
    rows.append(f"{NAME[m]} & " + " & ".join(c) + f" & {t(RUN[m, 'geometry', 'ifclite']['median_s'])} & {t(RUN[m, 'geometry', 'ifcnext cold']['median_s'])}")
table("kernels", "lrrrrrr", r" & \multicolumn{4}{c}{IfcOpenShell} & & \\ \cmidrule(lr){2-5}" + "\nModel & " + " & ".join(n for _, n in KN) + r" & IFClite & \nx{}", rows,
      r"Time to mesh all products with the kernels of IfcOpenShell on four threads, one run each. The number of products is given in parentheses where it differs from the default kernel.", "\\footnotesize\\setlength{\\tabcolsep}{4pt}")
all_products = lambda m, k: kr[m, k].get("products") == kr[m, "opencascade"].get("products")
best = {m: min(kr[m, k]["seconds"] for k, _ in KN if "seconds" in kr[m, k] and all_products(m, k)) for m in MODELS}  # fastest that leaves nothing out
gain = {m: best[m] / RUN[m, "geometry", "ifcnext cold"]["median_s"] for m in MODELS}
span("Kern", [gain[m] for m in REAL])
N["KernSyn"] = ratio(gain["syn20k.ifc"])

# --- reference solids -----------------------------------------------------------------------------
pc = lambda e: "$<$0.0001" if abs(e) < 1e-6 else f"{e * 100:+.4f}".replace("-", "$-$").replace("+", "$+$")
rows = []
for r in ANA:
    c = [(f"{pc(r[k]['error'])} & {i(r[k]['triangles'])}" if r[k]["closed"] else f"not closed & {i(r[k]['triangles'])}") if r[k] else "none & --" for k in ("ifcnext", "ifcopenshell")]
    rows.append(f"{r['case']} & {r['exact_m3']:.6f} & " + " & ".join(c))
table("analytic", "lrrrrr", r" & & \multicolumn{2}{c}{\nx{}} & \multicolumn{2}{c}{IfcOpenShell} \\ \cmidrule(lr){3-4}\cmidrule(l){5-6}" + "\nSolid & Exact (m$^3$) & Error (\\%) & Triangles & Error (\\%) & Triangles", rows,
      "Volume error of solids with a known volume, both libraries at default settings.")
N["NAnalytic"] = str(len(ANA))
N["PlanarErr"] = f"{max(abs(r['ifcnext']['error']) for r in ANA if not r['curved']) * 100:.6f}".rstrip("0")
for key, lib in (("CurvNx", "ifcnext"), ("CurvIos", "ifcopenshell")):
    e = [abs(r[lib]["error"]) * 100 for r in ANA if r["curved"] and r[lib]]
    N[key + "Min"], N[key + "Max"] = f"{min(e):.2f}", f"{max(e):.2f}"

# --- public files ---------------------------------------------------------------------------------
num = lambda k: np.array([float(p[k]) for p in PAIRS])
va, vb, aa, ab, bd, size = map(num, ("volume_ifcnext", "volume_ifcopenshell", "area_ifcnext", "area_ifcopenshell", "bounds_difference_m", "size_m"))
closed = (num("closed_ifcnext") == 1) & (num("closed_ifcopenshell") == 1) & (np.abs(vb) > 1e-9)
dv = np.abs(np.abs(va) - np.abs(vb))[closed] / np.abs(vb)[closed]
da = np.abs(aa - ab) / np.maximum(ab, 1e-12)
db = bd / size
both = [f for f in FILES if not f["error_ifcnext"] and not f["error_ifcopenshell"]]
pct = lambda x, lim: f"{np.mean(x <= lim) * 100:.1f}"
N.update(CorpusFiles=i(len(FILES)), CorpusPairs=i(len(PAIRS)), CorpusMB=i(sum(f["bytes"] for f in FILES) / 1e6), CorpusBoth=i(len(both)), ClosedPairs=i(closed.sum()), VolAgree=pct(dv, 0.01), VolTenth=pct(dv, 0.001), VolBad=i((dv > 0.01).sum()),
         AreaAgree=pct(da, 0.01), BoxAgree=pct(db, 0.001), BoxAgreeOne=pct(db, 0.01), InwardIos=i(((vb < 0) & closed).sum()), InwardNx=i(((va < 0) & closed).sum()), ClosedNx=f"{num('closed_ifcnext').mean() * 100:.1f}", ClosedIos=f"{num('closed_ifcopenshell').mean() * 100:.1f}",
         OnlyNx=i(sum(sum(f["only_ifcnext"].values()) for f in FILES)), OnlyIos=i(sum(sum(f["only_ifcopenshell"].values()) for f in FILES)),
         TriNx=f"{num('triangles_ifcnext').sum() / 1e6:.2f}", TriIos=f"{num('triangles_ifcopenshell').sum() / 1e6:.2f}")
two = lambda x, lim: f"{np.floor(np.mean(x <= lim) * 1e4) / 100:.2f}"
N["VolAgree"] = two(dv, 0.01)
verdict = Counter(d["verdict"] for d in DIFF)
assert sum(verdict.values()) == int((dv > 0.01).sum())
N.update(DiffUnits=str(verdict["file units"]), DiffCgalNx=str(verdict["cgal agrees with ifcnext"]), DiffStated={1: "one"}.get(verdict["stated volume agrees with ifcnext"], str(verdict["stated volume agrees with ifcnext"])), DiffCgalIos=str(verdict["cgal agrees with opencascade"]), DiffNone=str(verdict["none agree"]))
assert not verdict["cgal agrees with opencascade"] and not verdict["none agree"]  # the text says so
one_stated = next(d for d in DIFF if d["verdict"] == "stated volume agrees with ifcnext")
N.update(StatedFile=f"{one_stated['stated_net_volume']:.3f}", StatedNx=f"{one_stated['ifcnext_m3']:.3f}", StatedIos=f"{one_stated['opencascade_m3']:.3f}")
far = max((f for f in FILES if f["centered"]), key=lambda f: f["off_without_center"])
N.update(FarOff=i(far["off_without_center"]), FarPairs=i(far["closed_pairs"]), Refused=str(sum(bool(f["error_ifcopenshell"]) for f in FILES)), NoneNx=str(sum(f["n_ifcnext"] == 0 < f["n_ifcopenshell"] for f in FILES)),
         OnlyNxRead=i(sum(sum(f["only_ifcnext"].values()) for f in FILES if not f["error_ifcopenshell"])), MoreClosed=i(((num("closed_ifcnext") == 1) & (num("closed_ifcopenshell") == 0)).sum()), LessClosed=i(((num("closed_ifcnext") == 0) & (num("closed_ifcopenshell") == 1)).sum()))
SOURCE = {"community-sample-test-files": "buildingSMART community", "sample-test-files": "buildingSMART", "bim-whale-ifc-samples": "BIM Whale", "datasetschependomlaan": "Schependomlaan"}
fi, rows = num("file").astype(int), []
part = np.zeros(len(PAIRS))
part[closed] = dv
for k in [*SOURCE, None]:
    fs = {n for n, f in enumerate(FILES) if k in (None, f["source"])}
    m = np.isin(fi, list(fs))
    c = m & closed
    total = [sum(FILES[n][x] for n in fs) for x in ("bytes", "n_ifcnext", "n_ifcopenshell")]
    rows += ([r"\midrule"] if k is None else []) + [f"{SOURCE.get(k, 'All')} & {len(fs)} & {i(total[0] / 1e6)} & {i(total[1])} & {i(total[2])} & {i(c.sum())} & {two(part[c], 0.001)} & {two(part[c], 0.01)} & {two(da[m], 0.01)} & {two(db[m], 0.01)}"]
table("corpus", "lrrrrrrrrr", r" & & & \multicolumn{2}{c}{Products} & \multicolumn{3}{c}{Volume} & Area & Bounds \\ \cmidrule(lr){4-5}\cmidrule(lr){6-8}\cmidrule(lr){9-9}\cmidrule(l){10-10}" + "\nSource & Files & MB & \\nx{} & IOS & Compared & 0.1\\,\\% & 1\\,\\% & 1\\,\\% & 1\\,\\%", rows,
      r"Public files meshed by \nx{} and IfcOpenShell (IOS). The last columns give the percentage of products whose relative difference is at most the value in the header. Volumes are compared where both meshes are closed. A file that occurs in two sources is counted in the first.", "\\footnotesize\\setlength{\\tabcolsep}{4pt}")
schema = Counter((f["schema"] or "unreadable").upper() for f in FILES)
print("schemas", schema, "\nerrors", [(f["file"], f["error_ifcnext"], f["error_ifcopenshell"]) for f in FILES if f["error_ifcnext"] or f["error_ifcopenshell"]])

# --- operations -----------------------------------------------------------------------------------
op = lambda k: OPS[k]
OUTMB = lambda k: f"{op(k)['out_bytes'] / 1e6:,.1f}".replace(",", "{,}") if op(k)["out_bytes"] else "--"
LIST = [("Schependomlaan, 49 MB", [("edit schependomlaan ifcnext", "Set one property, save"), ("edit schependomlaan ifcopenshell", "The same with IfcOpenShell"), ("validate schependomlaan basic", "Check of references"), ("validate schependomlaan ids", "Check against an IDS file"),
                                  ("validate schependomlaan schema", "Check against the schema"), ("clash schependomlaan", "Clash of all products")]),
        ("Advanced Project, 44 MB", [("export advanced csv", "Convert to CSV"), ("export advanced xlsx", "Convert to Excel"), ("export advanced parquet", "Convert to Parquet"), ("export advanced sqlite", "Convert to SQLite"), ("export advanced glb", "Convert to GLB"),
                                    ("export advanced glb instances", "Convert to GLB with instances"), ("export advanced stl", "Convert to STL"), ("clash advanced", "Clash of all products")]),
        ("Synthetic, 1.1 GB", [("edit 1gb ifcnext", "Set one property, save"), ("export 1gb stl", "Convert to STL"), ("export 1gb glb", "Convert to GLB")])]
rows = []
for n, (g, xs) in enumerate(LIST):
    rows += ([r"\midrule"] if n else []) + [f"\\multicolumn{{4}}{{@{{}}l}}{{\\emph{{{g}}}}} \\\\"]
    rows += [f"\\hspace{{1em}}{lab} & {t(op(k)['median_s'])} & {mb(op(k)['mb'])} & {OUTMB(k)} \\\\" for k, lab in xs]
table("ops", "lrrr", "Operation & Time, median & Memory (MB) & Output (MB)", rows, r"Other operations, each as one command without a saved index.")
edit = op("edit schependomlaan ifcopenshell")["median_s"] / op("edit schependomlaan ifcnext")["median_s"]
N["EditRatio"] = ratio(edit)
N.update(EditBig=t(op("edit 1gb ifcnext")["median_s"]), EditBigMB=mb(op("edit 1gb ifcnext")["mb"]), StlBig=t(op("export 1gb stl")["median_s"]), StlBigGB=f"{op('export 1gb stl')['out_bytes'] / 1e9:.1f}", GlbBigMB=mb(op("export 1gb glb")["mb"]))
for j, wd in ((2, "Two"), (4, "Four")):
    for k, short in (("scan 1gb", "Scan"), ("geometry advanced", "Adv"), ("geometry synthetic", "Syn")):
        N[f"Sp{short}{wd}"] = f"{op(f'threads {k} 1')['median_s'] / op(f'threads {k} {j}')['median_s']:.1f}"

# --- damaged files and repository -----------------------------------------------------------------
res = FUZZ["results"]
N.update(FuzzSeeds=i(FUZZ["seeds"]), FuzzFiles=i(FUZZ["files"]), FuzzCrash=str(FUZZ["crashed_workers"]), FuzzSlow=t(FUZZ["slowest_s"]),
         FuzzPanic=i(sum(v.get("panic", 0) for k, v in res.items() if k != "kind")), FuzzOpen=f"{res['open'].get('ok', 0) / FUZZ['files'] * 100:.1f}", FuzzMesh=f"{res['mesh'].get('ok', 0) / FUZZ['files'] * 100:.1f}",
         LocK=str(REPO["rust_lines"] // 1000), NTests=i(REPO["test_functions"]))
(DATA / "numbers.tex").write_text("% made by experiments/make_tables.py\n" + "".join(f"\\newcommand{{\\{k}}}{{{v}}}\n" for k, v in N.items()), encoding="utf-8")
for k, v in N.items():
    print(f"{k:14} {v}")

# --- figures --------------------------------------------------------------------------------------
INK, SOFT, GRID = "#1f2937", "#6b7280", "#e5e7eb"
BLUE, ORANGE, AQUA, YELLOW = "#257de0", "#f47230", "#00b894", "#f2a600"
plt.rcParams.update({"font.family": "serif", "font.serif": ["STIXGeneral"], "mathtext.fontset": "stix", "font.size": 9, "axes.edgecolor": SOFT, "axes.linewidth": 0.6, "axes.labelcolor": INK, "text.color": INK, "xtick.color": SOFT, "ytick.color": SOFT,
                     "xtick.labelcolor": INK, "ytick.labelcolor": INK, "axes.grid": True, "grid.color": GRID, "grid.linewidth": 0.6, "axes.spines.top": False, "axes.spines.right": False, "legend.frameon": False, "lines.linewidth": 1.8,
                     "axes.axisbelow": True, "savefig.bbox": "tight", "savefig.pad_inches": 0.02, "pdf.fonttype": 42})
SERIES = [("first_open", "First open", BLUE, "o"), ("reopen", "Reopen", ORANGE, "s"), ("group", "Group by type", AQUA, "^"), ("filter", "Filter by name", YELLOW, "D")]
fig, ax = plt.subplots(1, 2, figsize=(6.6, 2.7))
gb = [d["bytes"] / 1e9 for d in SCALE.values()]
for key, lab, c, mk in SERIES:
    for a, f in ((ax[0], lambda d: st(d, key)["median_s"]), (ax[1], lambda d: max(st(d, key)["mb"], 0.1))):
        a.plot(gb, [f(d) for d in SCALE.values()], color=c, marker=mk, ms=6, mec="white", mew=1, label=lab, zorder=3)
ax[1].plot(gb, [x * 1000 for x in gb], color=SOFT, ls=(0, (5, 3)), lw=1)
ax[1].annotate("file size", (gb[1], gb[1] * 1000), xytext=(-4, 5), textcoords="offset points", ha="right", color=SOFT, fontsize=8)
ax[1].axhline(16 * 1024, color=SOFT, lw=0.8, ls=(0, (1, 2)))
ax[1].annotate("memory of the machine", (gb[0], 16 * 1024), xytext=(0, 3), textcoords="offset points", color=SOFT, fontsize=8)
for a, y in zip(ax, ("Time (s)", "Private memory (MB)")):
    a.set(xscale="log", yscale="log", xlabel="File size (GB)", ylabel=y, xticks=gb)
    a.set_xticklabels([f"{x:.1f}" if x < 10 else f"{x:.0f}" for x in gb])
    a.minorticks_off()
fig.legend(*ax[0].get_legend_handles_labels(), loc="upper center", ncol=4, bbox_to_anchor=(0.5, 1.07))
fig.tight_layout()
fig.savefig(FIG / "scale.pdf")

LS = [("ifcopenshell", "IfcOpenShell", BLUE, "o"), ("ifclite", "IFClite", ORANGE, "s"), ("ifcnext cold", "ifcnext, cold", AQUA, "^"), ("ifcnext warm", "ifcnext, warm", YELLOW, "D")]
fig, ax = plt.subplots(1, 5, figsize=(6.9, 2.2), sharey=True, sharex=True)
for a, (k, lab) in zip(ax, TASKS):
    for y, m in enumerate(MODELS):
        xs = [RUN[m, k, c]["median_s"] for c, *_ in LS]
        a.plot([min(xs), max(xs)], [y, y], color="#d1d5db", lw=1.2, zorder=2)
        for x, (c, l, col, mk) in zip(xs, LS):
            a.plot(x, y, color=col, marker=mk, ms=6, mec="white", mew=0.8, ls="", zorder=3, label=l if y == 0 else None)
    a.set(xscale="log", title=lab, xticks=[1e-3, 1e-1, 1e1], xlim=(3e-4, 400))
    a.title.set_fontsize(9)
    a.grid(axis="y", visible=False)
    a.minorticks_off()
ax[0].set_yticks(range(5), [NAME[m] for m in MODELS])
ax[0].set_ylim(4.5, -0.5)
ax[2].set_xlabel("Time (s)")
fig.legend(*ax[0].get_legend_handles_labels(), loc="upper center", ncol=4, bbox_to_anchor=(0.55, 1.09))
fig.tight_layout(w_pad=0.6)
fig.savefig(FIG / "libraries.pdf")

fig, ax = plt.subplots(1, 2, figsize=(6.6, 2.7))
for x, lab, c, ls in ((dv, "Volume, closed products", BLUE, "-"), (da, "Surface area", ORANGE, "--"), (db, "Bounding box", AQUA, "-.")):
    s = np.sort(np.maximum(x, 1e-7))
    ax[0].plot(s, np.arange(1, len(s) + 1) / len(s) * 100, color=c, ls=ls, label=lab)
ax[0].axvline(0.01, color=SOFT, lw=0.8, ls=(0, (1, 2)))
ax[0].annotate("1 %", (0.01, 3), xytext=(3, 0), textcoords="offset points", color=SOFT, fontsize=8)
ax[0].set(xscale="log", xlim=(1e-7, 1), ylim=(0, 101), xlabel="Relative difference", ylabel="Share of products (%)")
ax[0].legend(loc="lower right", fontsize=8, bbox_to_anchor=(0.86, 0.08), facecolor="white", frameon=True, edgecolor="none", framealpha=1)
x, y = np.abs(vb[closed]), np.abs(va[closed])
ok = dv <= 0.01
lim = (max(1e-8, x.min() / 2), x.max() * 2)
ax[1].plot(lim, lim, color=SOFT, lw=0.8)
ax[1].scatter(x[ok], y[ok], s=5, color=BLUE, lw=0, alpha=0.35, rasterized=True, label="within 1 %")
ax[1].scatter(x[~ok], y[~ok], s=14, color=ORANGE, marker="D", lw=0.3, ec="white", rasterized=True, label="more than 1 %")
ax[1].set(xscale="log", yscale="log", xlim=lim, ylim=lim, xlabel="Volume by IfcOpenShell (m$^3$)", ylabel="Volume by ifcnext (m$^3$)")
ax[1].legend(loc="upper left", fontsize=8, markerscale=2)
for a in ax:
    a.minorticks_off()
fig.tight_layout()
fig.savefig(FIG / "agreement.pdf", dpi=300)

fig, ax = plt.subplots(figsize=(4.2, 2.6))
ax.plot([1, 4], [1, 4], color=SOFT, lw=1, ls=(0, (5, 3)))
for k, lab, c, mk in (("scan 1gb", "Scan, 1.1 GB", BLUE, "o"), ("geometry advanced", "STL, Advanced Project", ORANGE, "s"), ("geometry synthetic", "STL, Synthetic", AQUA, "^")):
    y = [op(f"threads {k} 1")["median_s"] / op(f"threads {k} {j}")["median_s"] for j in (1, 2, 3, 4)]
    ax.plot((1, 2, 3, 4), y, color=c, marker=mk, ms=6, mec="white", mew=1, label=lab)
ax.set(xticks=(1, 2, 3, 4), yticks=(1, 2, 3, 4), xlabel="Threads", ylabel="Speedup")
ax.legend(loc="upper left", fontsize=8)
fig.savefig(FIG / "threads.pdf")
