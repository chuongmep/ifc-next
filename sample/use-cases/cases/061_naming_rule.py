"""Check names against a naming convention

Need: Storeys must be called Level 1, Level 2 and so on. Which ones are not?
From: [Naming LightingFixtures](https://community.osarch.org/discussion/comment/17431)
"""
import re

from usecase import check, model
import ifcnext

with ifcnext.open(model("office.ifc")) as m:
    names = [r["name"] for r in m.elements(types=["IfcBuildingStorey"], select=["name"])]
wrong = [n for n in names if not re.fullmatch(r"Level \d+", n)]
print("not as agreed:", wrong)

check(wrong, ["Ground floor"])
