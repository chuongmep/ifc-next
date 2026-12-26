"""List the fire compartments of a storey

Need: Fire compartments (IfcSpatialZone) vanish from the tree of most viewers.
From: [IfcSpatialZone and IfcExternalSpatialElement confusion](https://forums.buildingsmart.org/t/ifcspatialzone-and-ifcexternalspatialelement-confusion-about-low-to-high-levels-in-spatial-tree/3495)
"""
from usecase import check, model
import ifcnext

with ifcnext.open(model("questions/fire-zone.ifc")) as m:
    zones = {r["name"]: r["storey"] for r in m.elements(types=["IfcSpatialZone"], select=["name", "storey"])}
    print(zones)

check(zones, {"Zone1": "L1"})
