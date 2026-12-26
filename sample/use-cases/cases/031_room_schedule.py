"""Make a room schedule with areas

Need: You need number, name, area and storey of each room, and the total.
From: [Revit: schedule as property sets missing area and perimeter in IFC](https://forums.autodesk.com/t5/revit-architecture-forum/revit-schedule-as-property-sets-missing-area-and-perimeter-in/td-p/8835632)
"""
from usecase import check, model
import ifcnext

AREA = "Qto_SpaceBaseQuantities.NetFloorArea"
with ifcnext.open(model("office.ifc")) as m:
    # the room name is LongName, which records do not have: attribute 7 of IfcSpace
    long_name = {e["id"]: e["args"][7] for e in m.entities("IfcSpace")}
    rooms = list(m.elements(types=["IfcSpace"], select=["id", "name", "storey", AREA]))
for r in rooms:
    print(f"{r['name']}  {long_name[r['id']]:14} {r['storey']:14} {r[AREA]:8.2f} m2")
total = sum(r[AREA] for r in rooms)
print(f"total {total:.2f} m2")

check(total, 3 * (6.75 + 4.75) * 7.7)
