"""Change the material of one element

Need: One slab is poured in a stronger concrete. The other elements with the same material must keep theirs.
From: [Linked IFC: change material](https://forums.autodesk.com/t5/revit-architecture-forum/linked-ifc-change-material/td-p/13345484)
"""
from usecase import check, model, output
import ifcnext

path = output("stronger-slab.ifc")
def concrete(file):
    with ifcnext.open(file) as m:
        rows = m.group(by="material", types=["IfcSlab", "IfcColumn"])["rows"]
    return {r["keys"][0]: r["count"] for r in rows}


with ifcnext.open(model("office.ifc")) as m:
    slab = next(m.elements(types=["IfcSlab"], where=["name=Slab 0"], select=["id"]))["id"]
ifcnext.edit(model("office.ifc"), [{"op": "set_material", "element": slab, "material": "Concrete C40/50"}], output=path, overwrite=True)
print("before:", concrete(model("office.ifc")))
print("after: ", concrete(path))

check(concrete(model("office.ifc")), {"Concrete C30/37": 6})
check(concrete(path), {"Concrete C30/37": 5, "Concrete C40/50": 1})
