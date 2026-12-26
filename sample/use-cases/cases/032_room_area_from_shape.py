"""Get room areas when the file has none

Need: The rooms are there, but the exporter wrote no area.
From: [SVG floorplan: space names and areas](https://community.osarch.org/discussion/166/)
"""
from usecase import check, meshes, model
import ifcnext

def floor_area(mesh):
    """The area of the triangles that face down."""
    total = 0.0
    for a, b, c in ([mesh.points[i] for i in t] for t in mesh.triangles):
        up = ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])) / 2
        total -= min(up, 0)
    return total


with ifcnext.open(model("buildingsmart/Building-Architecture.ifc")) as m:
    names = {r["id"]: r["name"] for r in m.elements(types=["IfcSpace"], select=["id", "name"])}
    areas = {names[i]: floor_area(s) for i, s in meshes(m, types=["IfcSpace"], exclude=[]).items()}
for name, area in areas.items():
    print(f"{name:14} {area:.2f} m2")

check(sorted(areas), ["entry hall", "living room"])
check(all(1 < a < 40 for a in areas.values()), True)
