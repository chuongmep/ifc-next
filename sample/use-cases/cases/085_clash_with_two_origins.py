"""Clash two models that have different origins

Need: Each discipline has its own origin. Only the map conversion says how they fit together.
From: [IFC models appear aligned in Navisworks but not in Trimble Connect](https://community.trimble.com/question/ifc-models-appear-aligned-in-navisworks-but-not-tc)
"""
from usecase import check, model
import ifcnext

paths = [model("buildingsmart/Building-Architecture.ifc"), model("buildingsmart/Infra-Road.ifc")]
origin = []
for path in paths:
    with ifcnext.open(path) as m:
        origin.append([round(x, 3) for x in next(m.entities("IfcMapConversion"))["args"][2:5]])
print("map origins:", *origin)

marker = {"where": ["name=geo-reference"]}  # the same thing on the map, in both models
report = ifcnext.clash([{"path": p, "name": n} for p, n in zip(paths, "AB")], [
    {"name": "Marker", "kind": "hard", "tolerance": 0, "a": {"models": ["A"], **marker}, "b": {"models": ["B"], **marker}}])
met = report["tests"][0]["count"]
print("the two markers meet:", bool(met), "- warnings:", report.get("warnings", []))

# they are at one place on the map, though not in the coordinates of the files
check([origin[0] != origin[1], met, len(report["warnings"])], [True, 1, 1])
