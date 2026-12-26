"""Find pipes that are too close to a wall

Need: Pipes need 50 mm of free space for insulation. Touching is not the only problem.
From: [BlenderBIM: clash detection first impressions](https://community.osarch.org/discussion/1000)
Limit: A key that ifcnext does not know, such as a misspelt option, is ignored without a message.
"""
from usecase import check, limit, model
import ifcnext

TEST = {"name": "Insulation", "kind": "clearance", "tolerance": 0.05,
        "a": {"models": ["mep"], "types": ["IfcPipeSegment"]}, "b": {"models": ["office"], "types": ["IfcWall"]}}
report = ifcnext.clash([model("mep.ifc"), model("office.ifc")], [TEST])
gap = {c["a"]["name"]: c["distance"] for c in report["tests"][0]["clashes"]}
for name, d in gap.items():
    print(f"{name}: {d * 1000:.0f} mm")
try:
    ifcnext.clash([model("mep.ifc")], [{"kind": "clearance", "tolrance": 0.05}])
    refused = False
except ifcnext.Error:
    refused = True
limit("the misspelt key `tolrance` is accepted and the test runs with 1 mm", refused)

check(gap, {"Branch A": 0.03, "Branch B": 0.03}, 5e-4)
