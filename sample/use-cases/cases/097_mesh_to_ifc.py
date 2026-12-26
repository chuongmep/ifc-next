"""Turn a mesh into an IFC element

Need: A scan or a sculptor delivers a mesh. It must become an element with a class and properties.
From: [Converting 3D files (PLY / STL / glTF) to IFC?](https://github.com/IfcOpenShell/IfcOpenShell/discussions/4503)
"""
from usecase import check, meshes, output
import ifcnext

path = output("pyramid.ifc")
points = [0, 0, 0, 2, 0, 0, 2, 2, 0, 0, 2, 0, 1, 1, 3]
triangles = [0, 2, 1, 0, 3, 2, 0, 1, 4, 1, 2, 4, 2, 3, 4, 3, 0, 4]
with ifcnext.Writer(path, project="Garden", units="m") as w:
    w.storey("Ground", 0)
    shape = w.mesh(points, triangles, color="#C8A060")
    w.element("IfcBuildingElementProxy", name="Pyramid", items=[shape], psets={"Artwork": {"Artist": "unknown"}})
with ifcnext.open(path) as m:
    pyramid = next(iter(meshes(m).values()))
    ok = m.validate("schema")["ok"]
print(f"{pyramid.volume:.3f} m3, passes the schema check: {ok}")

check([pyramid.volume, ok], [2 * 2 * 3 / 3, True])
