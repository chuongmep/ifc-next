"""Find the height of each wall

Need: Some files keep the height as a quantity, others only in the shape. You want one answer.
From: [How to find wall height](https://www.github.com/IfcOpenShell/IfcOpenShell/discussions/3028)
"""
from usecase import check, meshes, model
import ifcnext

with ifcnext.open(model("buildingsmart/Building-Architecture.ifc")) as m:
    names = {r["id"]: r["name"] for r in m.elements(types=["IfcWall"], select=["id", "name"])}
    heights = {names[i]: round(s.size[2], 3) for i, s in meshes(m, types=["IfcWall"]).items()}
for name, height in heights.items():
    print(f"{height:6.3f} m  {name}")

check(len(heights), 4)
check(all(2 < h < 6 for h in heights.values()), True)
