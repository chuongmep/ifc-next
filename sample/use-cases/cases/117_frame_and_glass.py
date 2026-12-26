"""Tell the frame of a window from its glass

Need: The materials of a window are constituents, not layers, and other programs show only one of them.
From: [IfcMaterialConstituent and IfcMaterial](https://community.graphisoft.com/t5/Collaboration-with-other/IfcMaterialConstituent-gt-IfcMaterial-Material-Attribute-lt-AC/td-p/333835)
"""
from usecase import check, model
import ifcnext

with ifcnext.open(model("workshop.ifc")) as m:
    window = m.materials(types=["IfcWindow"])["elements"][0]
    filtered = [r["name"] for r in m.elements(types=["IfcWindow"], where=["material~glass"], select=["name"])]
parts = {p["name"]: (p["material"], p["share"], p["volume"]) for p in window["parts"]}
for name, (material, share, volume) in parts.items():
    print(f"{name:8} {material:8} {share:.0%} = {volume:.3f} m3")

whole = 1.5 * 0.1 * 1.2
check(parts, {"Frame": ("Timber", 0.2, 0.2 * whole), "Glazing": ("Glass", 0.8, 0.8 * whole)})
check(filtered, ["Window"])
