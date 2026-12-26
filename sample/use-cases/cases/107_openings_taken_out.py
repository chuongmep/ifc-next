"""Check that the openings are taken out of the volumes

Need: A slab or wall with holes has the volume of the full one, so too much is ordered.
From: [IFC to RVT to IFC: correct volumes](https://forums.autodesk.com/t5/revit-architecture-forum/ifc-to-rvt-to-ifc-correct-volumes-revit/m-p/13888299)
"""
from usecase import check, meshes, model
import ifcnext

NET, GROSS = "Qto_WallBaseQuantities.NetVolume", "Qto_WallBaseQuantities.GrossVolume"
with ifcnext.open(model("office.ifc")) as m:
    walls = list(m.elements(types=["IfcWall"], select=["id", "name", NET, GROSS]))
    shapes = meshes(m, types=["IfcWall"])
wrong = [w["name"] for w in walls if abs(shapes[w["id"]].volume - w[NET]) > 0.001 * w[NET]]
front = next(w for w in walls if w["name"] == "Wall S 0")
print(f"{front['name']}: {front[GROSS]:.3f} m3 without openings, {front[NET]:.3f} m3 with them, {shapes[front['id']].volume:.3f} m3 in 3D")
print(f"{len(walls)} walls, {len(wrong)} with a wrong net volume")

check(wrong, [])
check(front[NET], 0.3 * (12.3 * 3 - 2 * 1.5 * 1.2 - 1.0 * 2.1))
