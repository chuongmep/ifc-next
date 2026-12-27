"""Get gross and net wall areas side by side

Need: Painters are paid for the gross area up to a limit, plasterers for the net one.
From: [Wall gross areas and volumes](https://forums.autodesk.com/t5/revit-architecture-forum/wall-gross-areas-and-volumes/td-p/8625262)
"""
from usecase import check, model
import ifcnext

AREAS = ["Qto_WallBaseQuantities.GrossSideArea", "Qto_WallBaseQuantities.NetSideArea"]
with ifcnext.open(model("office.ifc")) as m:
    rows = m.group(by="type_name", types=["IfcWall"], sum=AREAS)["rows"]
areas = {r["keys"][0]: r["sums"] for r in rows}
for name, (gross, net) in areas.items():
    print(f"{name:14} gross {gross:7.2f} m2, net {net:7.2f} m2, openings {gross - net:6.2f} m2")

gross = 6 * 12.3 * 3 + 6 * 7.7 * 3
check(areas["Exterior 300"], [gross, gross - 12 * 1.5 * 1.2 - 1.0 * 2.1])
check(areas["Interior 200"], [3 * 7.7 * 3, 3 * (7.7 * 3 - 0.9 * 2.1)])
