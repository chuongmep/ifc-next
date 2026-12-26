"""Find elements that have no material

Need: The cost and carbon tools stop at elements without a material. They should be found before the file is sent.
From: [IFC misses material information](https://speckle.community/t/ifc-misses-material-information/20066)
"""
from usecase import check, model
import ifcnext

with ifcnext.open(model("workshop.ifc")) as m:
    bare = [r["name"] for r in m.elements(types=["IfcWall", "IfcSlab", "IfcColumn", "IfcWindow", "IfcFurniture"], where=["!material?"], select=["name"])]
    vague = sorted({e["name"] for e in m.materials()["elements"] if any(p["material"] and p["volume"] is None for p in e["parts"])})
print("no material:", bare)
print("materials, but not how much of each:", vague)

check(bare, ["Workbench"])
check(vague, ["Roof"])
