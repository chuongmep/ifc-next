"""Give a copied element its own GlobalId

Need: Two elements share a GlobalId. One of them needs a new one, and everything else must stay.
From: [Guarantee unique IFC GUID after IFC export](https://forums.autodesk.com/t5/revit-ideas/guarantee-unique-ifc-guid-after-ifc-export/idi-p/8303730)
"""
import uuid

from usecase import check, model, output
import ifcnext

LETTERS = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz_$"
n = uuid.UUID("7d0c1f0e-3f5c-4c0e-9a43-2f1f0f6a9b11").int  # uuid.uuid4() in real life
new = "".join(LETTERS[n >> 6 * k & 63] for k in reversed(range(22)))

path = output("new-guid.ifc")
with ifcnext.open(model("office.ifc")) as m:
    column = next(m.elements(where=["name=Column 1"], select=["id"]))["id"]
ifcnext.edit(model("office.ifc"), [{"op": "set_attribute", "id": column, "attribute": "GlobalId", "value": new}], output=path, overwrite=True)
with ifcnext.open(path) as m:
    name = next(m.elements(where=[f"guid={new}"], select=["name"]))["name"]
print(new, name)

check(name, "Column 1")
