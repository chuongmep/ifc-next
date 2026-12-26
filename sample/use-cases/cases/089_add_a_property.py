"""Add a property to elements

Need: Asset numbers are missing in the model and you do not have the program that made it.
From: [How to add a new property and value to an object?](https://community.osarch.org/discussion/711)
"""
from usecase import check, model, output
import ifcnext

path = output("asset-numbers.ifc")
with ifcnext.open(model("office.ifc")) as m:
    doors = sorted(r["id"] for r in m.elements(types=["IfcDoor"], select=["id"]))
ifcnext.edit(model("office.ifc"), [
    {"op": "set_property", "element": door, "pset": "Asset", "name": "Number", "value": f"D-{n:03}"} for n, door in enumerate(doors, 1)
], output=path, overwrite=True)
with ifcnext.open(path) as m:
    numbers = [r["Asset.Number"] for r in m.elements(types=["IfcDoor"], select=["Asset.Number"])]
print(numbers)

check(sorted(numbers), ["D-001", "D-002", "D-003", "D-004"])
