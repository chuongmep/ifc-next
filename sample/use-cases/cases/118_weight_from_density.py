"""Get weights from the density of the materials

Need: The crane driver needs kilograms, and the file has volumes and the density of each material.
From: [Materials properties of IFC](https://community.safe.com/transformers-9/materials-properties-of-ifc-8940)
"""
from usecase import check, model
import ifcnext

with ifcnext.open(model("workshop.ifc")) as m:
    rows = m.materials(list=False)["materials"]
weight = {r["material"]: r["weight"] for r in rows if r["weight"] is not None}
for r in rows:
    if r["material"]:
        print(f"{r['material']:16} {r['volume']:7.3f} m3 x {r['density'] or '?':>6} kg/m3 = {'?' if r['weight'] is None else round(r['weight'])} kg")
print("weight not known:", [r["material"] for r in rows if r["material"] and (r["weight"] is None or r["unknown"])])

check(weight, {"Brick": 5.4 * 1800, "Concrete C25/30": 4.8 * 2400, "Steel S355": 0.12 * 7850, "Mineral wool": 3.6 * 40}, 1e-6)
