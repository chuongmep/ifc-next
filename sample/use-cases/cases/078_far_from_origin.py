"""Convert a model that is hundreds of kilometres from the origin

Need: At map coordinates the mesh shivers or falls apart, because 3D formats keep 32 bits.
From: [IFC import bug (mesh corrupted far from origin)](https://discourse.mcneel.com/t/ifc-import-bug/176907)
"""
from usecase import check, meshes, model, output
import ifcnext

with ifcnext.open(model("questions/thin-plate-at-utm.ifc")) as m:
    far = next(iter(meshes(m).values()))
    near = next(iter(meshes(m, center=True).values()))
    text = m.convert(output("far.obj"), overwrite=True) and open(output("far.obj"), encoding="utf-8").read()
print("where it is:       ", [round(x, 3) for x in far.size], "m")
print("moved to the origin:", [round(x, 3) for x in near.size], "m")
x = {line.split()[1] for line in text.splitlines() if line.startswith("v ")}
thickness = max(map(float, x)) - min(map(float, x))
print("where it is, in OBJ:", round(thickness, 3), "m thick: OBJ is text and has no such limit")

check(near.size, [0.1, 0.01, 1.0], 1e-6)
check(thickness, 0.1, 1e-5)
