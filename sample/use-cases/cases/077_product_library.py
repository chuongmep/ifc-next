"""Open a product library of a manufacturer

Need: The downloaded window is only a type in a library, so every viewer shows nothing.
From: [BIMobject IFC files always show No Geometry](https://community.osarch.org/discussion/3428/bimobject-ifc-files-in-project-library-always-show-no-geometry-geometry-is-on-instance-not-on-t)
Limit: The shape of a type without an occurrence is not converted. A warning says so.
"""
from usecase import check, limit, model
import ifcnext

with ifcnext.open(model("questions/product-library.ifc")) as m:
    types = [r["name"] for r in m.elements(types=["Ifc*Type"], select=["name"])]
    placed = m.count(where=["container?"])
    _, report = m.convert_bytes("glb")
print(f"types {types}, placed elements: {placed}, in the 3D file: {report['geometry']['products']}")
for w in report["warnings"]:
    print("warning:", w)
limit("the shape of a type is not converted", report["geometry"]["products"])

check([types, len(report["warnings"])], [["W"], 1])
