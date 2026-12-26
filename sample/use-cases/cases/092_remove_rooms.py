"""Remove rooms before sending a model

Need: Rooms cover everything in the viewer of the contractor. Send the model without them.
From: [Remove IfcSpaces with IfcOpenShell](https://community.osarch.org/discussion/265)
"""
from usecase import check, model, output
import ifcnext

path = output("no-rooms.ifc")
with ifcnext.open(model("office.ifc")) as m:
    rooms = [r["id"] for r in m.elements(types=["IfcSpace"], select=["id"])]
result = ifcnext.edit(model("office.ifc"), [{"op": "delete_element", "ids": rooms}], output=path, overwrite=True)
print(result["saved"])
with ifcnext.open(path) as m:
    left = [m.count(types=[t]) for t in ["IfcSpace", "IfcWall", "IfcDoor"]]

check(left, [0, 15, 4])
