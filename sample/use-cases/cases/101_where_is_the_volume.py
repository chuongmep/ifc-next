"""Find in which quantity set each class keeps its volume

Need: A report needs volumes, and every class has them in a set of another name.
From: [Volume stored](https://forums.buildingsmart.org/t/volume-stored/2547)
"""
from usecase import check, model
import ifcnext

with ifcnext.open(model("office.ifc")) as m:
    total = {}
    for r in m.elements(select=["type", "props"]):
        for name, values in r["props"].items():
            if "NetVolume" in values:
                key = (r["type"], f"{name}.NetVolume")
                total[key] = total.get(key, 0) + values["NetVolume"]
    unit = m.units(fields=[field for _, field in total])["fields"]
for (kind, field), volume in sorted(total.items()):
    print(f"{kind:12} {field:36} {volume:8.3f} {unit[field]}")

check(total["IFCSLAB", "Qto_SlabBaseQuantities.NetVolume"], 3 * 12.3 * 8.3 * 0.2)
check(set(unit.values()), {"m³"})
