"""Read a map position from an IFC2X3 file

Need: IFC2X3 has no map conversion, so exporters hide the position in a property set of the site.
From: [IFCgref to correct geo-referencing](https://community.osarch.org/discussion/2224/ifcgref-to-correct-geo-referencing)
"""
from usecase import check, model
import ifcnext

with ifcnext.open(model("questions/georef-in-ifc2x3.ifc")) as m:
    site = next(m.elements(types=["IfcSite"], select=["props"]))["props"]
    position = site["ePSet_MapConversion"]
print(position)

check(position, {"Eastings": 659064.934, "Northings": 5299450.462})
