"""Compare the stated volume with the shape

Need: Slabs come out ten times too small after an export. Which quantities can you trust?
From: [Qto_SlabBaseQuantities scaled twice](https://github.com/Autodesk/revit-ifc/issues/1026)
Limit: There is no ready made check that compares quantities with the geometry. The case does it in ten lines.
"""
from usecase import check, limit, meshes, model
import ifcnext

def compare(path):
    """Elements whose stated net volume is more than 2 % off the shape."""
    with ifcnext.open(path) as m:
        stated = {}
        for r in m.elements(select=["id", "name", "props"]):
            for name, values in (r.get("props") or {}).items():
                if name.startswith("Qto_") and "NetVolume" in values:
                    stated[r["id"]] = (r["name"], values["NetVolume"])
        shapes = meshes(m)
    return [(name, round(v, 3), round(shapes[i].volume, 3)) for i, (name, v) in stated.items()
            if i in shapes and abs(shapes[i].volume - v) > 0.02 * shapes[i].volume]


bad = compare(model("questions/wrong-quantities.ifc"))
print("wrong file:", bad)
good = compare(model("buildingsmart/Building-Architecture.ifc"))
print("good file: ", good)
limit("no rule of `validate` can read the volume of a shape", False)

check(bad, [("W", 0.279, 3.0)])
check(good, [])
