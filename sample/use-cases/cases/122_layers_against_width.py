"""Check that the layers of a wall add up to its width

Need: The layers were exported, but one was changed later and the wall is no longer as thick as its layers.
From: [Export wall layers information to IFC](https://forums.autodesk.com/t5/revit-architecture-forum/export-wall-layers-information-to-ifc/td-p/13678747)
"""
from usecase import check, model
import ifcnext

WIDTH = "Qto_WallBaseQuantities.Width"
METRES = {"mm": 0.001, "m": 1, "ft": 0.3048}
with ifcnext.open(model("office.ifc")) as m:
    unit = m.units(fields=[WIDTH])["fields"][WIDTH]
    width = {r["id"]: r[WIDTH] * METRES[unit] for r in m.elements(types=["IfcWall"], select=["id", WIDTH])}
    walls = m.materials(types=["IfcWall"], shapes=False)["elements"]
layers = {e["id"]: [p["thickness"] for p in e["parts"] if p["kind"] == "layer"] for e in walls}
wrong = [i for i, thick in layers.items() if thick and abs(sum(thick) - width[i]) > 0.0005]
print(f"{sum(map(bool, layers.values()))} walls with layers, {len(wrong)} whose layers do not add up to the width")

check(len([t for t in layers.values() if t]), 12)
check(wrong, [])
