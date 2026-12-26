"""Change a quantity that has a unit of its own

Need: A door width is stored as 0.9 with the metre as its unit, in a project in millimetres. What do you write to make it 1000 mm?
From: [Units for quantities](https://community.osarch.org/discussion/comment/23117/)
"""
from usecase import check, model, output
import ifcnext

WIDTH = "Qto_DoorBaseQuantities.Width"
path = output("wider-door.ifc")
with ifcnext.open(model("mixed-units.ifc")) as m:
    door = next(m.elements(types=["IfcDoor"], where=["name=Door in metres"], select=["id"]))["id"]
# numbers go in as they come out: in the unit of the project
ifcnext.edit(model("mixed-units.ifc"), [{"op": "set_quantity", "element": door, "qto": "Qto_DoorBaseQuantities", "name": "Width", "value": 1000}],
             output=path, overwrite=True)
with ifcnext.open(path) as m:
    read = next(m.elements(where=["name=Door in metres"], select=[WIDTH]))[WIDTH]
    stored = sorted(e["args"][3] for e in m.entities("IfcQuantityLength") if e["args"][0] == "Width")
print(f"read again: {read} mm, stored in the file: {stored}")

check(read, 1000.0, 1e-9)
check(stored, [1.0, 800.0], 1e-9)
