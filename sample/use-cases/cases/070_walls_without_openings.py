"""Get walls as if they had no openings

Need: For the gross area or the brick layout you want the wall without its holes.
From: [Extracting IfcWall verts but without openings](https://www.github.com/IfcOpenShell/IfcOpenShell/discussions/4460)
"""
from usecase import check, meshes, model
import ifcnext

with ifcnext.open(model("office.ifc")) as m:
    net = sum(s.volume for s in meshes(m, types=["IfcWall"]).values())
    gross = sum(s.volume for s in meshes(m, types=["IfcWall"], openings=False).values())
print(f"gross {gross:.3f} m3, net {net:.3f} m3, openings {gross - net:.3f} m3")

check(gross, 6 * 3 * 0.3 * (12.3 + 7.7) + 3 * 7.7 * 3 * 0.2, 1e-3)
check(gross - net, 0.3 * (12 * 1.8 + 2.1) + 3 * 0.2 * 0.9 * 2.1, 1e-3)
