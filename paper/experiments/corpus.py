"""Every IFC file of the public corpus, meshed by ifcnext and by IfcOpenShell and compared product by product.

    python corpus.py FOLDER [FOLDER ...]
"""
import gzip
import hashlib
import json
import os
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import numpy as np

from common import CLI, DATA, ENV, save, say

WORK = Path("/tmp/bench-corpus")
WORK.mkdir(exist_ok=True)
seen, files = set(), []
for root in sys.argv[1:]:
    for f in sorted(Path(root).rglob("*")):
        if f.suffix.lower() != ".ifc" or not f.is_file():
            continue
        b = f.read_bytes()
        h = hashlib.sha256(b).hexdigest()
        if h in seen or not b.lstrip(b"\xef\xbb\xbf \r\n").startswith(b"ISO-10303-21"):
            continue
        seen.add(h)
        files.append((f, h, len(b), Path(root).name))
files.sort(key=lambda x: -x[2])
say(len(files), "distinct files", sum(x[2] for x in files) / 1e6, "MB")


def one(lib, f, h):
    out = WORK / f"{h[:16]}-{lib}.json"
    if out.exists():
        return json.loads(out.read_text())
    try:
        r = subprocess.run([sys.executable, str(Path(__file__).with_name("meshstat.py")), lib, str(f), str(out)], capture_output=True, text=True, timeout=1200, env=ENV)
        v = json.loads(out.read_text()) if r.returncode == 0 else {"error": f"exit {r.returncode}: {r.stderr[-200:]}"}
    except subprocess.TimeoutExpired:
        v = {"error": "timeout after 1200 s"}
    out.write_text(json.dumps(v))
    return v


def compare(item):
    f, h, size, source = item
    a, b = one("ifcnext", f, h), one("ifcopenshell", f, h)
    info = subprocess.run([CLI, "-f", "json", "info", str(f), "--no-index"], capture_output=True, text=True, env=ENV)
    d = json.loads(info.stdout) if info.returncode == 0 else {}
    row = {"file": f.name, "source": source, "bytes": size, "schema": d.get("schema"), "entities": d.get("entities"), "failed": a.get("failed"), "warnings": a.get("warnings"),
           "error_ifcnext": a.get("error"), "error_ifcopenshell": b.get("error")}
    pa, pb = a.get("products", {}), b.get("products", {})
    row.update(n_ifcnext=len(pa), n_ifcopenshell=len(pb), both=len(pa.keys() & pb.keys()))
    row["only_ifcnext"] = _types(pa, pa.keys() - pb.keys())
    row["only_ifcopenshell"] = _types(pb, pb.keys() - pa.keys())
    pairs, common = [], sorted(pa.keys() & pb.keys())
    # a file far from the origin is exported with --center: take out the constant offset
    shift = np.median([np.subtract(pb[k]["lo"], pa[k]["lo"]) for k in common], axis=0) if a.get("centered") and common else np.zeros(3)
    row["centered"] = bool(a.get("centered"))
    if row["centered"]:  # closed products off by more than 1 % when the file is not centred
        raw = a["volumes_without_center"]
        both = [k for k in common if pa[k]["closed"] and pb[k]["closed"] and abs(pb[k]["v"]) > 1e-9]
        row["closed_pairs"], row["off_without_center"] = len(both), sum(abs(abs(raw.get(k, 0)) - abs(pb[k]["v"])) > 0.01 * abs(pb[k]["v"]) for k in both)
    for k in common:
        x, y = pa[k], pb[k]
        size_ = max(np.ptp([y["lo"], y["hi"]], axis=0).max(), 1e-9)
        box = max(np.abs(np.subtract(x["lo"], y["lo"]) + shift).max(), np.abs(np.subtract(x["hi"], y["hi"]) + shift).max())
        pairs.append([int(k), x["type"], x["v"], y["v"], x["a"], y["a"], float(box), float(size_), x["closed"], y["closed"], x["n"], y["n"]])
    say(f"{size / 1e6:7.1f} MB {f.name[:50]:50} {len(pa):6} {len(pb):6} {row['error_ifcnext'] or ''} {row['error_ifcopenshell'] or ''}")
    return row, pairs


def _types(p, ks):
    out = {}
    for k in ks:
        out[p[k]["type"]] = out.get(p[k]["type"], 0) + 1
    return out


with ThreadPoolExecutor(4) as ex:
    res = list(ex.map(compare, files))
save("corpus_files.json", [r for r, _ in res])
with gzip.open(DATA / "corpus_products.csv.gz", "wt", compresslevel=9) as w:
    w.write("file,id,type,volume_ifcnext,volume_ifcopenshell,area_ifcnext,area_ifcopenshell,bounds_difference_m,size_m,closed_ifcnext,closed_ifcopenshell,triangles_ifcnext,triangles_ifcopenshell\n")
    for i, (r, ps) in enumerate(res):
        for p in ps:
            w.write(",".join([str(i)] + [f"{x:.8g}" if isinstance(x, float) else str(int(x)) if isinstance(x, bool) else str(x) for x in p]) + "\n")
