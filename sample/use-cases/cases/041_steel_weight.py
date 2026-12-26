"""Add up the weight of a steel structure

Need: The crane needs the weight of each assembly, and the fabricator the total.
From: [Advance Steel weight export to IFC](https://forums.autodesk.com/t5/advance-steel-ideas/advance-steel-weight-export-to-ifc/idi-p/10120011)
"""
from usecase import check, model
import ifcnext

with ifcnext.open(model("steel.ifc")) as m:
    weight = {r["id"]: r.get("Qto_BeamBaseQuantities.NetWeight") or r.get("Qto_PlateBaseQuantities.NetWeight") for r in m.elements(
        types=["IfcBeam", "IfcPlate"], select=["id", "Qto_BeamBaseQuantities.NetWeight", "Qto_PlateBaseQuantities.NetWeight"])}
    names = {r["id"]: r["name"] for r in m.elements(types=["IfcElementAssembly"], select=["id", "name"])}
    total = {names[int(r["args"][4][1:])]: sum(weight[int(p[1:])] for p in r["args"][5])
             for r in m.entities("IfcRelAggregates") if int(r["args"][4][1:]) in names}
for mark, kg in total.items():
    print(f"{mark}: {kg:.2f} kg")

check(total, {"B1": 6 * 42.2 + 2 * 4.71, "B2": 4 * 42.2 + 2 * 4.71})
