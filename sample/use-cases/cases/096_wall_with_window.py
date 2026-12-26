"""Write a wall with a window from code

Need: You generate a building from a script and need real IFC walls and openings, not a mesh.
From: [Adding a wall with an opening (xBIM)](https://stackoverflow.com/questions/70613647/adding-a-wall-with-an-opening-xbim)
Limit: With `extend_start` or `extend_end` the quantities of the wall leave out the extra length.
"""
from usecase import check, limit, meshes, output
import ifcnext

path = output("wall.ifc")
with ifcnext.Writer(path, project="House", units="m", seed="house") as w:
    w.storey("Ground floor", 0)
    w.wall([0, 0], [5, 0], 0.3, 3, name="Plain", openings=[{"offset": 2, "width": 1.2, "height": 1.5, "sill": 0.9}])
    w.wall([0, 4], [5, 4], 0.3, 3, name="Extended", extend_start=0.15, extend_end=0.15)
with ifcnext.open(path) as m:
    stated = {r["name"]: r["props"]["Qto_WallBaseQuantities"]["NetVolume"] for r in m.elements(types=["IfcWall"], select=["name", "props"])}
    names = {r["id"]: r["name"] for r in m.elements(types=["IfcWall"], select=["id", "name"])}
    real = {names[i]: s.volume for i, s in meshes(m, types=["IfcWall"]).items()}
print("stated:", stated)
print("shape: ", real)
limit("the quantities of an extended wall are too small", abs(stated["Extended"] - real["Extended"]) < 1e-3)

check([stated["Plain"], real["Plain"]], [0.3 * (5 * 3 - 1.2 * 1.5)] * 2)
check(real["Extended"], 0.3 * 5.3 * 3)
