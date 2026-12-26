"""Get the area of a wall that has no quantities

Need: The exporter wrote no quantities, so the area must come from the 3D shape.
From: [To get the area of a wall](https://community.osarch.org/discussion/1336/)
"""
from usecase import check, meshes, model
import ifcnext

with ifcnext.open(model("questions/door-at-wall-end.ifc")) as m:
    wall = next(iter(meshes(m, types=["IfcWall"]).values()))
thickness = min(wall.size)
side = wall.volume / thickness
print(f"{side:.2f} m2 on one side, {thickness:.2f} m thick")

check(side, 5 * 3 - 1 * 2.0, 1e-3)  # 5 x 3 m less a door of 1 x 2 m
