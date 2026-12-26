"""List the holes the builder has to leave open

Need: Every pipe and duct through a slab or wall needs a hole. Which size, and where?
From: [Clash detection for IFC file](https://forums.autodesk.com/t5/navisworks-forum/clash-detection-for-ifc-file/td-p/5064656)
"""
from usecase import check, model
import ifcnext

MARGIN = 0.05  # metres on every side
report = ifcnext.clash([model("mep.ifc"), model("office.ifc")], [
    {"name": "Holes", "kind": "hard", "tolerance": 0.01, "a": {"models": ["mep"]}, "b": {"models": ["office"], "types": ["IfcSlab", "IfcWall"]}}])
holes = {}
for c in report["tests"][0]["clashes"]:
    low, high = c["box"]
    holes[c["b"]["name"]] = [round(b - a + 2 * MARGIN, 2) for a, b in zip(low, high)]
for name, size in sorted(holes.items()):
    print(f"{name:10} {size} m")

check(holes["Slab 1"][:2], [0.2, 0.2], 0.011)  # a riser of 100 mm
