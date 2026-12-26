"""Compare the stated volume with the shape

Need: Slabs come out ten times too small after an export. Which quantities can you trust?
From: [Qto_SlabBaseQuantities scaled twice](https://github.com/Autodesk/revit-ifc/issues/1026)
"""
from usecase import check, model
import ifcnext

def compare(path):
    """Elements whose stated net volume is more than 2 % off the shape."""
    with ifcnext.open(path) as m:
        return m.validate("quality", only=["quality.volume"])["rules"][0]["failures"]


bad = compare(model("questions/wrong-quantities.ifc"))
for b in bad:
    print(f"wrong file: {b['name']}: {b['message']}")
good = compare(model("buildingsmart/Building-Architecture.ifc"))
print("good file: ", good)

check([b["message"] for b in bad], ["NetVolume says 0.279 m³, its shape has 3 m³ (9.29 %)"])
check(good, [])
