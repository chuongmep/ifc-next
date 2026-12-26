"""Give the elements of an imported file their materials

Need: The file came without materials. A list says which class gets which one.
From: [Assigning materials to imported IFC files](https://forums.autodesk.com/t5/revit-architecture-forum/assigning-materials-to-imported-ifc-files/td-p/8710320)
"""
from usecase import check, model, output
import ifcnext

MATERIAL = {"IfcSlab": "Concrete C30/37", "IfcDoor": "Oak"}
path = output("with-materials.ifc")
with ifcnext.Editor(model("mixed-units.ifc")) as e, ifcnext.open(model("mixed-units.ifc")) as m:
    for kind, name in MATERIAL.items():
        # a material that is not in the file yet is added once
        e.set_material([r["id"] for r in m.elements(types=[kind], where=["!material?"], select=["id"])], name)
    e.save(path, overwrite=True)
with ifcnext.open(path) as m:
    volume = {r["material"]: r["volume"] for r in m.materials(list=False)["materials"]}
for name, v in volume.items():
    print(f"{name:16} {v:6.3f} m3")

check(volume, {"Concrete C30/37": 2 * 6 * 4 * 0.2, "Oak": 0.9 * 0.1 * 2.1 + 0.8 * 0.1 * 2.1})
