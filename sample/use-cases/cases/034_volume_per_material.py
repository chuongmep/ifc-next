"""Get volumes per material from the shapes

Need: The model has no volume quantities, but you need cubic metres per material for an estimate.
From: [How to extract IFC quantity volume?](https://discourse.mcneel.com/t/how-to-extract-ifc-quantity-volume/127645)
"""
from usecase import check, meshes, model
import ifcnext

from collections import defaultdict

with ifcnext.open(model("buildingsmart/Building-Structural.ifc")) as m:
    material = {r["id"]: r["material"] for r in m.elements(select=["id", "material"])}
    stated = m.group(by="material", types=["IfcBeam"], sum=["Qto_BeamBaseQuantities.NetVolume"])["rows"][0]
    total = defaultdict(float)
    for i, shape in meshes(m, types=["IfcBeam", "IfcWall", "IfcFooting"]).items():
        total[material[i]] += shape.volume
for name, v in sorted(total.items()):
    print(f"{v:8.3f} m3  {name}")

# the timber girders do have a stated volume: both ways agree
check(total[stated["keys"][0]], stated["sums"][0], 1e-3)
