"""Editing, export, validation, clash and thread scaling of ifcnext, with IfcOpenShell where it does the same job.

    python operations.py SCHEPENDOMLAAN.ifc ADVANCED.ifc SYNTHETIC_1GB.ifc
"""
import json
import os
import shutil
import sys

from common import ROOT, clear_cache, cli, run, say, save, settle, summary

ios_edit = """
import sys, ifcopenshell, ifcopenshell.api.pset, ifcopenshell.util.element as ue
f = ifcopenshell.open(sys.argv[1]); e = f.by_id(int(sys.argv[3]))
ps = ue.get_psets(e, psets_only=True).get('Pset_WallCommon')
ps = f.by_id(ps['id']) if ps else ifcopenshell.api.pset.add_pset(f, product=e, name='Pset_WallCommon')
ifcopenshell.api.pset.edit_pset(f, pset=ps, properties={'FireRating': 'REI60'})
f.write(sys.argv[2])
"""
house, adv, big = sys.argv[1:4]
R = {}
TMP = "/tmp/bench-ops"


def fresh():
    shutil.rmtree(TMP, ignore_errors=True)
    os.makedirs(TMP)


def rec(key, reps, *args, cold=True, py=None):
    rs = []
    for _ in range(reps):
        fresh()
        if cold:
            clear_cache()
        rs.append(run(py) if py else cli(*args))
        settle()
        size = sum(os.path.getsize(os.path.join(TMP, x)) for x in os.listdir(TMP))
    R[key] = {**summary(rs), "out_bytes": size, "tail": rs[-1]["out"][-300:] if len(rs[-1]["out"]) < 4000 else ""}
    try:
        d = json.loads(rs[-1]["out"])
        R[key]["report"] = {k: d[k] for k in d if isinstance(d[k], (int, float, str))} if isinstance(d, dict) else None
    except ValueError:
        pass
    if rs[-1]["rc"] not in (0, 1):
        R[key]["err"] = rs[-1]["err"]
    save("operations.json", R)
    say(f"{key:34} {R[key]['median_s']:9.3f} s {R[key]['mb']:8.1f} MB rc {R[key]['rc']} out {size / 1e6:.1f} MB")


def spec(path):
    ids = [json.loads(x)["id"] for x in cli("-f", "ndjson", "elements", path, "-t", "IfcWall*", "-s", "id", "--limit", "1", "--no-index")["out"].split("\n") if x]
    p = "/tmp/bench-spec.json"
    json.dump([{"op": "set_property", "element": ids[0], "pset": "Pset_WallCommon", "name": "FireRating", "value": "REI60"}], open(p, "w"))
    return p, ids[0]


for name, f, n in (("schependomlaan", house, 5), ("1gb", big, 3)):
    p, wall = spec(f)
    rec(f"edit {name} ifcnext", n, "edit", f, p, "-o", f"{TMP}/o.ifc")
    if name != "1gb":
        rec(f"edit {name} ifcopenshell", n, py=[sys.executable, "-c", ios_edit, f, f"{TMP}/o.ifc", str(wall)])
for e in ("csv", "xlsx", "parquet", "sqlite", "glb", "stl", "obj"):
    rec(f"export advanced {e}", 5, "convert", adv, f"{TMP}/o.{e}")
rec("export advanced glb instances", 5, "convert", adv, f"{TMP}/o.glb", "--instances", "2")
rec("export 1gb stl", 1, "convert", big, f"{TMP}/o.stl")
rec("export 1gb glb", 1, "convert", big, f"{TMP}/o.glb")
rules = ROOT / "crates/ifcnext-validate/rules"
for name, f in (("schependomlaan", house), ("advanced", adv)):
    rec(f"validate {name} basic", 5, "-f", "json", "validate", f)
    rec(f"validate {name} schema", 3, "-f", "json", "validate", f, "--schema", "--max", "1")
    rec(f"validate {name} ids", 5, "-f", "json", "validate", f, "--rules", rules / "basic.ids", "--max", "1")
    rec(f"validate {name} iso19650", 5, "-f", "json", "validate", f, "--rules", rules / "iso19650-basic.json", "--max", "1")
    rec(f"clash {name}", 3, "-f", "json", "clash", f)
for j in (1, 2, 3, 4):
    rec(f"threads scan 1gb {j}", 5, "-j", j, "-f", "json", "info", big, "--no-index")
    rec(f"threads geometry advanced {j}", 5, "-j", j, "convert", adv, f"{TMP}/o.stl", "--no-index")
    rec(f"threads geometry synthetic {j}", 5, "-j", j, "convert", os.path.join(os.path.dirname(big), "syn20k.ifc"), f"{TMP}/o.stl", "--no-index")
fresh()
clear_cache()
