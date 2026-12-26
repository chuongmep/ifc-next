"""Cut a door that touches the end of the wall

Need: The door is flush with the end of the wall, and a piece of wall above it disappears.
From: [IFC geometry issue: walls with openings](https://forums.autodesk.com/t5/revit-architecture-forum/ifc-geometry-issue-walls-with-openings/td-p/11701819)
"""
from usecase import check, meshes, model
import ifcnext

volume = {}
for name in ["door-at-wall-end", "gable-wall", "opening-in-curved-wall"]:
    with ifcnext.open(model(f"questions/{name}.ifc")) as m:
        volume[name] = next(iter(meshes(m, types=["IfcWall"]).values())).volume
        print(f"{volume[name]:7.4f} m3  {name}")

check(volume["door-at-wall-end"], (5 * 3 - 1 * 2) * 0.2, 1e-4)
check(volume["gable-wall"], (5 * 3 - 2.5 * 1.0 - 1) * 0.2, 1e-4)
