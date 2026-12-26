"""List all materials of a model

Need: Which materials are used, wherever they are: on a wall, in a layer, in the frame of a window?
From: [IFC materials](https://forums.buildingsmart.org/t/ifc-materials/4861)
"""
from usecase import check, model
import ifcnext

with ifcnext.open(model("workshop.ifc")) as m:
    materials = {r["name"]: r["props"].get("Pset_MaterialCommon", {}) for r in m.elements(types=["IfcMaterial"], select=["name", "props"])}
    used = {r["material"]: r["elements"] for r in m.materials(shapes=False, list=False)["materials"]}
for name, common in sorted(materials.items()):
    print(f"{name:16} in {used.get(name, 0)} elements, density {common.get('MassDensity', 'not given')}")

check(used, {"Brick": 2, "Mineral wool": 3, "Timber": 2, "Glass": 1, "Steel S355": 1, "Concrete C25/30": 1, None: 3})
check(materials["Steel S355"], {"MassDensity": 7850.0})
