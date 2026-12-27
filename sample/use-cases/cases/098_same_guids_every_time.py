"""Keep the GlobalIds when a model is exported again

Need: Every export makes new GlobalIds, and all comments and links to the elements are lost.
From: [Change GUID of element?](https://community.osarch.org/discussion/comment/13304)
"""
from usecase import check, output
import ifcnext

def export(name, seed):
    path = output(name)
    with ifcnext.Writer(path, project="House", units="m", seed=seed) as w:
        w.storey("Ground floor", 0)
        w.wall([0, 0], [5, 0], 0.3, 3, name="W1")
    with ifcnext.open(path) as m:
        return next(m.elements(types=["IfcWall"], select=["guid"]))["guid"]


text = [export("a.ifc", "house"), export("b.ifc", "house")]
number = [export("c.ifc", 2026), export("d.ifc", 2026)]
print("seed as text:  ", *text)
print("seed as number:", *number)

check([text[0], number[0]], [text[1], number[1]])
