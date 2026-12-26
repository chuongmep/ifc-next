"""Find ducts that run through walls and slabs

Need: The MEP engineer sends a separate file. Where does it collide with the architecture?
From: [Clash detection for IFC file](https://forums.autodesk.com/t5/navisworks-forum/clash-detection-for-ifc-file/td-p/5064656)
"""
from usecase import check, model
import ifcnext

TEST = {"name": "MEP against building", "kind": "hard", "tolerance": 0.01,
        "a": {"models": ["mep"]}, "b": {"models": ["office"], "types": ["IfcWall", "IfcSlab"]}}
report = ifcnext.clash([model("mep.ifc"), model("office.ifc")], [TEST])
found = []
for c in report["tests"][0]["clashes"]:
    found.append((c["a"]["name"], c["b"]["name"]))
    print(f"{c['a']['name']:12} {c['b']['name']:10} {-c['distance'] * 1000:4.0f} mm deep at", [round(x, 2) for x in c["point"]])

check(sorted(found), [("Riser", "Slab 1"), ("Riser", "Slab 2"), ("Supply duct", "Wall I 0")])
