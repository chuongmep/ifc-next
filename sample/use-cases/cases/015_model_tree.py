"""Print the structure of a project

Need: You want the project, sites, buildings, storeys and elements as a tree, with sites inside sites.
From: [IFC hierarchy retrieval: get elements under IfcSpace](https://github.com/xBimTeam/XbimEssentials/issues/76)
"""
from usecase import check, model
import ifcnext

lines = []


def show(node, depth=0):
    lines.append("  " * depth + f"{node['type'][3:].lower()}: {node['name']}")
    for child in node["children"]:
        show(child, depth + 1)


with ifcnext.open(model("buildingsmart/Building-Architecture.ifc")) as m:
    for root in m.tree():
        show(root)
print("\n".join(lines))

check(lines[:4], ["project: ifc silly sample scene - project", "  site: environment - site", "    site: house - site", "      building: Single-family house"])
check(any("furniture: kitchen" in line for line in lines), True)
