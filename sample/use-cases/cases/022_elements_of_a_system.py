"""List the elements of a system

Need: You need every pipe, pump and duct that belongs to one MEP system.
From: [Group IfcPipeSegment elements as IfcSystem](https://forums.sketchup.com/t/group-ifcpipesegment-elements-as-ifcsystem/229471)
"""
from usecase import check, model
import ifcnext

systems = {}
for path in ["mep.ifc", "buildingsmart/Building-Hvac.ifc"]:
    with ifcnext.open(model(path)) as m:
        names = {r["id"]: r["name"] for r in m.elements(select=["id", "name"])}
        for rel in m.entities("IfcRelAssignsToGroup"):
            members, group = rel["args"][4], rel["args"][6]
            systems[names[int(group[1:])]] = [names[int(ref[1:])] for ref in members]
for system, members in systems.items():
    print(f"{system}: {', '.join(members)}")

check(systems["Heating"], ["Riser", "Branch A", "Branch B", "Pump"])
check(len(systems["house - chimney flue"]), 3)
