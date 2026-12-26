"""Read the quantities of the walls

Need: You look for the area and volume of walls and get an empty list.
From: [Empty list of quantity sets in IFC file](https://www.github.com/IfcOpenShell/IfcOpenShell/discussions/2914)
"""
from usecase import check, model
import ifcnext

AREA = "Qto_WallBaseQuantities.NetSideArea"
with ifcnext.open(model("office.ifc")) as m:
    fields = [f["field"] for f in m.call("fields", types=["IfcWall"])["properties"]]
    print("quantities in this file:", [f for f in fields if f.startswith("Qto_")])
    area = {r["name"]: r[AREA] for r in m.elements(types=["IfcWall"], select=["name", AREA])}
print("Wall S 0:", area["Wall S 0"], "m2")

# 12.3 x 3.0 less a door 1.0 x 2.1 and two windows 1.5 x 1.2
check(area["Wall S 0"], 12.3 * 3 - 2.1 - 2 * 1.8)
