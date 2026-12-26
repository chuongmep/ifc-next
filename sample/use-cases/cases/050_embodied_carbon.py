"""Estimate the embodied carbon of a structure

Need: An early life cycle analysis needs kilograms of CO2 from the volumes in the model.
From: [Whole Building Lifecycle Analysis](https://community.osarch.org/discussion/comment/22015)
"""
from usecase import check, meshes, model
import ifcnext

# example factors in kg CO2e per m3: replace them with the ones of your own declarations
FACTORS = {"concrete_reinforced_in-situ": 300, "stone_sand-lime": 220, "wood_spruce_beam": 60}
with ifcnext.open(model("buildingsmart/Building-Structural.ifc")) as m:
    material = {r["id"]: r["material"] for r in m.elements(select=["id", "material"])}
    volume = {}
    for i, shape in meshes(m, types=["IfcBeam", "IfcWall", "IfcFooting"]).items():
        volume[material[i]] = volume.get(material[i], 0) + shape.volume
carbon = {name: v * FACTORS[name] for name, v in volume.items()}
for name, kg in sorted(carbon.items(), key=lambda x: -x[1]):
    print(f"{kg:8.0f} kg  {name}")

check(set(carbon), set(FACTORS))
