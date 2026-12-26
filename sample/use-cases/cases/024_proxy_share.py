"""Measure how much of a model has no real class

Need: Everything exported as IfcBuildingElementProxy is useless for quantities. How bad is it?
From: [SketchUp 2023.1 IFC importer broken](https://forums.sketchup.com/t/sketchup-2023-1-ifc-importer-broken/242494)
"""
from usecase import check, model
import ifcnext

share = {}
for name in ["Infra-Rail.ifc", "Building-Architecture.ifc"]:
    with ifcnext.open(model("buildingsmart/" + name)) as m:
        solid = [r["type"] for r in m.elements(where=["container?"], select=["type"])]
        share[name] = solid.count("IFCBUILDINGELEMENTPROXY") / len(solid)
        print(f"{name:28} {share[name]:.0%} of {len(solid)} elements are proxies")

check(share["Infra-Rail.ifc"] < 0.05, True)
