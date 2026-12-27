"""Find elements that belong to no storey

Need: Elements without a storey cannot be filtered by floor, and many programs never show them.
From: [MEP IFC does not show location data](https://community.trimble.com/question/mep-ifc-does-not-show-location-data)
"""
from usecase import check, model
import ifcnext

with ifcnext.open(model("questions/element-without-storey.ifc")) as m:
    lost = list(m.elements(types=["IfcBuildingElement*"], where=["!container?"], select=["guid", "type", "name"]))
    for r in lost:
        print(r)

    unplaced = m.tree()[0].get("unplaced", [])  # tree() names them too
print("not in the tree:", [n["name"] for n in unplaced])

check([[r["name"] for r in lost], [n["name"] for n in unplaced]], [["Loose"], ["Loose"]])
