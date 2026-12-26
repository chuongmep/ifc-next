"""List the layers of a wall

Need: You need each layer of a wall build-up with its material and thickness.
From: [Get wall layers and materials](https://community.osarch.org/discussion/510/)
"""
from usecase import check, model
import ifcnext

def follow(m, ref):
    return m.get_entity(int(ref[1:]))["args"]


with ifcnext.open(model("office.ifc")) as m:
    layers = []
    for ref in follow(m, next(m.entities("IfcMaterialLayerSetUsage"))["args"][0])[0]:
        layer = follow(m, ref)
        layers.append((follow(m, layer[0])[0], layer[1]))
for name, thickness in layers:
    print(f"{thickness:5.0f} mm  {name}")

check(layers, [("Render", 20.0), ("Mineral wool", 100.0), ("Concrete C30/37 wall", 180.0)])
