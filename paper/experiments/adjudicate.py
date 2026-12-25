"""Closed products whose volumes differ by more than 1 %, computed again with the exact CGAL kernel of IfcOpenShell.

    python adjudicate.py FOLDER [FOLDER ...]     (after corpus.py, with the same folders)
"""
import csv
import gzip
import json
import sys
from pathlib import Path

import ifcopenshell
import ifcopenshell.geom as G
import ifcopenshell.util.element as E
import ifcopenshell.util.unit as U
import numpy as np

from common import DATA, save, say

files = json.loads((DATA / "corpus_files.json").read_text())
with gzip.open(DATA / "corpus_products.csv.gz", "rt") as h:
    bad = [p for p in csv.DictReader(h) if p["closed_ifcnext"] == p["closed_ifcopenshell"] == "1" and abs(float(p["volume_ifcopenshell"])) > 1e-9
           and abs(abs(float(p["volume_ifcnext"])) - abs(float(p["volume_ifcopenshell"]))) > 0.01 * abs(float(p["volume_ifcopenshell"]))]
models, rows = {}, []
for p in bad:
    info = files[int(p["file"])]
    if p["file"] not in models:
        path = next(f for d in sys.argv[1:] for f in Path(d).rglob(info["file"]) if f.stat().st_size == info["bytes"])
        models[p["file"]] = ifcopenshell.open(str(path))
    f = models[p["file"]]
    v, w = abs(float(p["volume_ifcnext"])), abs(float(p["volume_ifcopenshell"]))
    try:
        g = G.create_shape(G.settings(), f.by_id(int(p["id"])), geometry_library="cgal").geometry
        x, t = np.array(g.verts).reshape(-1, 3), np.array(g.faces).reshape(-1, 3)
        x = x - x.mean(0)
        c = abs(float(np.einsum("ij,ij->i", x[t[:, 0]], np.cross(x[t[:, 1]], x[t[:, 2]])).sum() / 6))
    except Exception as e:  # noqa: BLE001
        c = None
        say(p["id"], str(e)[:100])
    scale = U.calculate_unit_scale(f) ** 3
    same = lambda a, b: a is not None and abs(a - b) <= 0.01 * abs(b)
    # the volume that the authoring program wrote into the file, if any
    stated = next((float(q["NetVolume"]) for q in E.get_psets(f.by_id(int(p["id"])), qtos_only=True).values() if q.get("NetVolume")), None)
    verdict = "file units" if same(w * scale, v) and not same(w, v) else "cgal agrees with ifcnext" if same(c, v) else "stated volume agrees with ifcnext" if same(c, w) and same(stated, v) else "cgal agrees with opencascade" if same(c, w) else "none agree"
    rows.append({"file": info["file"], "id": int(p["id"]), "type": p["type"], "ifcnext_m3": v, "opencascade_m3": w, "cgal_m3": c, "stated_net_volume": stated, "verdict": verdict})
    say(rows[-1])
save("disagreements.json", rows)
