"""Repair a mesh with a face turned inside out

Need: One face of the box points the wrong way, so a strict program throws the element away.
From: [Inconsistent face winding in faceted body](https://github.com/Autodesk/revit-ifc/issues/1031)
"""
from usecase import check, meshes, model
import ifcnext

volumes = []
for name in ["flipped-face-brep", "flipped-face-mesh"]:
    with ifcnext.open(model(f"questions/{name}.ifc")) as m:
        volumes.append(next(iter(meshes(m).values())).volume)
print(volumes)

check(volumes, [1.0, 1.0])
