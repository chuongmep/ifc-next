"""Merge two models into one file

Need: The client wants one IFC file for the whole building, not one per discipline.
From: [IFC import and merge](https://community.osarch.org/discussion/447)
"""
from usecase import check, meshes, model, output
import ifcnext

path = output("office-and-pipes.ifc")
r = ifcnext.merge([model("office.ifc"), model("mep.ifc")], path, overwrite=True)
for part in r["models"]:
    print(part["entities"], "entities, on the storeys of the first file:", [j["name"] for j in part["joined"]])
with ifcnext.open(path) as m:
    storeys = [r["name"] for r in m.elements(types=["IfcBuildingStorey"], select=["name"])]
    pump = next(iter(m.elements(types=["IfcPump"], select=["storey"])))
    elements, drawn = m.count(where=["container?"]), len(meshes(m))
    ok = m.validate("schema")["ok"]
print(elements, "elements on", storeys, "with the pump on", pump["storey"], "valid:", ok)
separate = 0
for name in ["office.ifc", "mep.ifc"]:
    with ifcnext.open(model(name)) as m:
        separate += len(meshes(m))

check([len(storeys), elements, drawn, ok], [3, 49 + 10, separate, True])  # the 10 include the four ports of the pipes
