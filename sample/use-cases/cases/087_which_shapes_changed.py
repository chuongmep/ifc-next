"""Find elements whose shape or place changed

Need: The properties are the same but somebody moved a wall. Compare the geometry too.
From: [Using the xBIM Essentials to read and highlight the difference between two IFC files](https://github.com/xBimTeam/XbimEssentials/issues/513)
"""
from usecase import check, meshes, model, output
import ifcnext

def shapes(path):
    with ifcnext.open(path) as m:
        guid = {r["id"]: (r["guid"], r["name"]) for r in m.elements(select=["id", "guid", "name"])}
        return {guid[i]: [*s.low, *s.high, s.volume] for i, s in meshes(m).items()}


with ifcnext.open(model("office.ifc")) as m:  # the new version: one column is 200 mm shorter
    column = next(m.elements(where=["name=Column 1"], select=["id"]))["id"]
    shape = int(m.get_entity(column)["args"][6][1:])
    body = int(m.get_entity(shape)["args"][2][0][1:])
    solid = int(m.get_entity(body)["args"][3][0][1:])
changed = output("shorter-column.ifc")
ifcnext.edit(model("office.ifc"), [{"op": "set_attribute", "id": solid, "attribute": "Depth", "value": 2800}], output=changed, overwrite=True)

old, new = shapes(model("office.ifc")), shapes(changed)
different = [name for guid, name in old.keys() & new.keys()
             if max(abs(a - b) for a, b in zip(old[guid, name], new[guid, name])) > 0.001]
print("shape changed:", different)

check(different, ["Column 1"])
