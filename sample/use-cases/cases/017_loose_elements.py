"""Find elements that belong to no storey

Need: Elements without a storey cannot be filtered by floor, and many programs never show them.
From: [MEP IFC does not show location data](https://community.trimble.com/question/mep-ifc-does-not-show-location-data)
Limit: `tree()` leaves such elements out without a warning, and a plain `validate` does not name them.
"""
from usecase import check, limit, model
import ifcnext

with ifcnext.open(model("questions/element-without-storey.ifc")) as m:
    lost = list(m.elements(types=["IfcBuildingElement*"], where=["!container?"], select=["guid", "type", "name"]))
    for r in lost:
        print(r)

    names = []

    def walk(nodes):
        for n in nodes:
            names.append(n["name"])
            walk(n["children"])

    walk(m.tree())
    limit("the loose element is not in tree(): use the filter !container?", "Loose" in names)

check([r["name"] for r in lost], ["Loose"])
