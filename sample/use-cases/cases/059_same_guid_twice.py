"""Find a GlobalId that is used twice

Need: Two elements with one GlobalId: issues and comparisons then point at the wrong one.
From: [IfcDiff silently ignores duplicate GlobalIds](https://github.com/IfcOpenShell/IfcOpenShell/issues/10595)
"""
from usecase import check, model
import ifcnext

from collections import Counter

with open(model("office.ifc"), encoding="utf-8") as f:
    text = f.read()
with ifcnext.open(model("office.ifc")) as m:
    guid = {r["name"]: r["guid"] for r in m.elements(types=["IfcColumn"], select=["name", "guid"])}
copied = text.replace(guid["Column 1"], guid["Column 0"])  # what a copy tool does

with ifcnext.open_bytes(copied.encode()) as m:
    used = Counter(r["guid"] for r in m.elements(select=["guid"]))
    twice = [g for g, n in used.items() if n > 1]
    names = [r["name"] for r in m.elements(where=[f"guid={twice[0]}"], select=["name"])]
print(twice, names)

check(names, ["Column 0", "Column 1"])
