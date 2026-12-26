"""Take off ducts whose width and height are empty

Need: The file has the length of a duct, but its width and height come out empty.
From: [IFC quantities](https://forums.autodesk.com/t5/revit-mep-forum/ifc-quantities/td-p/7105402)
"""
from usecase import check, meshes, model
import ifcnext

SET = "Qto_DuctSegmentBaseQuantities"
with ifcnext.open(model("mep.ifc")) as m:
    duct = next(m.elements(types=["IfcDuctSegment"], select=["id", "name", f"{SET}.Length", f"{SET}.Width"]))
    shape = meshes(m, types=["IfcDuctSegment"])[duct["id"]]
length, width, height = shape.size
print(f"{duct['name']}: stated length {duct[f'{SET}.Length']} mm, stated width {duct[f'{SET}.Width']}")
print(f"from the shape: {length:.2f} m long, {width * 1000:.0f} x {height * 1000:.0f} mm")
sheet = 2 * (width + height) * length
print(f"sheet metal: {sheet:.2f} m2")

check(duct[f"{SET}.Width"], None)
check(sheet, 2 * (0.4 + 0.25) * 10)
