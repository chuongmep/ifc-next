"""Find the thickness of a wall from its shape

Need: The type name says nothing and there is no Width, so measure the shape.
From: [Determine wall thickness from geometry](https://community.osarch.org/discussion/140)
"""
from usecase import check, meshes, model
import ifcnext

with ifcnext.open(model("office.ifc")) as m:
    stated = {r["id"]: r["Qto_WallBaseQuantities.Width"] for r in m.elements(types=["IfcWall"], select=["id", "Qto_WallBaseQuantities.Width"])}
    measured = {i: round(min(s.size[:2]) * 1000) for i, s in meshes(m, types=["IfcWall"], openings=False).items()}
print(sorted(set(measured.values())), "mm")

check(measured, {i: int(w) for i, w in stated.items()})
