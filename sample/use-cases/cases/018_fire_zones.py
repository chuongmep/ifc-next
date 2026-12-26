"""List the fire compartments of a storey

Need: Fire compartments (IfcSpatialZone) vanish from the tree of most viewers.
From: [IfcSpatialZone and IfcExternalSpatialElement confusion](https://forums.buildingsmart.org/t/ifcspatialzone-and-ifcexternalspatialelement-confusion-about-low-to-high-levels-in-spatial-tree/3495)
Limit: Zones joined by IfcRelReferencedInSpatialStructure are not in `tree()` and have no storey.
"""
from usecase import check, limit, model
import ifcnext

with ifcnext.open(model("questions/fire-zone.ifc")) as m:
    names = {r["id"]: r["name"] for r in m.elements(select=["id", "name"])}
    zones = {}
    for rel in m.entities("IfcRelReferencedInSpatialStructure"):
        _, _, _, _, elements, storey = rel["args"]
        for ref in elements:
            zones[names[int(ref[1:])]] = names[int(storey[1:])]
    print(zones)
    record = next(m.elements(types=["IfcSpatialZone"], select=["name", "storey"]))
    limit("the storey of the zone is empty: read the relation yourself, as here", record["storey"] is not None)

check(zones, {"Zone1": "L1"})
