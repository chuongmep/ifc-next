"""Show all the parts of an element with two shapes

Need: The beam has two shape representations and only the first one is shown.
From: [Missing entity in IfcProductDefinitionShape](https://society.solibri.com/topic/2049/missing-entity-in-ifcproductdefinitionshape)
"""
from usecase import check, meshes, model
import ifcnext

with ifcnext.open(model("questions/beam-with-two-shapes.ifc")) as m:
    beam = next(iter(meshes(m).values()))
print(f"{beam.volume:.3f} m3, {beam.size[0]:.1f} m long")

check([beam.volume, beam.size[0]], [2.0, 4.0])
