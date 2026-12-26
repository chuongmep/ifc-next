"""Make an STL file for a 3D printer

Need: You want a printed model of the bridge without its site and railings.
From: [3D printing](https://community.graphisoft.com/t5/Documentation/3D-printing/m-p/119085/highlight/true)
"""
from usecase import check, model, output
import ifcnext

path = output("bridge.stl")
with ifcnext.open(model("buildingsmart/Infra-Bridge.ifc.gz")) as m:
    report = m.convert(path, exclude=["IfcSite", "IfcRailing", "IfcSign", "IfcSpace", "IfcOpeningElement"], overwrite=True)
print(report["geometry"]["triangles"], "triangles")

check(report["bytes"], 84 + 50 * report["geometry"]["triangles"])  # the size of a binary STL
