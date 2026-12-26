"""Rename a storey

Need: The storeys must be called what the client calls them, without opening the authoring program.
From: [Issue with renaming My Storey](https://community.osarch.org/discussion/comment/18618)
"""
from usecase import check, model, output
import ifcnext

path = output("renamed.ifc")
with ifcnext.open(model("office.ifc")) as m:
    storey = next(m.elements(types=["IfcBuildingStorey"], where=["name=Ground floor"], select=["id"]))["id"]
ifcnext.edit(model("office.ifc"), [{"op": "set_attribute", "id": storey, "attribute": "Name", "value": "Level 0"}], output=path, overwrite=True)
with ifcnext.open(path) as m:
    doors = m.count(types=["IfcDoor"], where=["storey=Level 0"])
print("doors on Level 0:", doors)

check(doors, 2)
