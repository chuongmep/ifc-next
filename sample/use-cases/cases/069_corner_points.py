"""Get the corner points of an element

Need: You need the real coordinates of a wall, not its local placement.
From: [Extract coordinates from IFC (python)](https://stackoverflow.com/questions/37897234/extract-coordinates-from-ifc-python)
"""
from usecase import check, meshes, model
import ifcnext

with ifcnext.open(model("office.ifc")) as m:
    wall = next(m.elements(types=["IfcWall"], where=["name=Wall E 1"], select=["id"]))["id"]
    shape = meshes(m, types=["IfcWall"])[wall]
corners = sorted({tuple(round(x, 3) for x in p) for p in shape.points})
print(*corners, sep="\n")

check(len(corners), 8)
check([corners[0], corners[-1]], [(11.85, 0.15, 3.2), (12.15, 7.85, 6.2)])
