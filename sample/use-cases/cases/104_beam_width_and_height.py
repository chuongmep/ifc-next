"""Get the width and height of beams

Need: IFC has no width and height quantity for a beam, but its formwork or cladding needs both.
From: [Width and height of IfcBeam](https://forums.buildingsmart.org/t/width-and-height-of-ifcbeam/4213)
"""
from usecase import check, meshes, model
import ifcnext

with ifcnext.open(model("steel.ifc")) as m:
    tag = {r["id"]: r["tag"] for r in m.elements(types=["IfcBeam"], select=["id", "tag"])}
    # the box around each shape, in metres: right for beams along x or y
    sizes = {}
    for i, shape in meshes(m, types=["IfcBeam"]).items():
        width, length = sorted(shape.size[:2])
        sizes[tag[i]] = {"length": length, "width": width, "height": shape.size[2]}
for name, s in sizes.items():
    print(f"{name}: {s['length']:.2f} m long, {s['width'] * 1000:.0f} x {s['height'] * 1000:.0f} mm")

check(sizes, {"B1": {"length": 6.0, "width": 0.15, "height": 0.3}, "B2": {"length": 4.0, "width": 0.15, "height": 0.3}})
