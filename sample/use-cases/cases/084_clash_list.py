"""Send clashes as a table with storeys

Need: Whoever fixes the clashes needs a list: which elements, on which floor, at what place.
From: [Clash detection: general object vs MEP](https://connect.allplan.com/forum/topics/topic/topics/bimplus-user-forum/clash-detection-general-object-vs-mep.html)
"""
import csv

from usecase import check, model, output
import ifcnext

report = ifcnext.clash([model("mep.ifc"), model("office.ifc")], [
    {"name": "Hard", "kind": "hard", "tolerance": 0.01, "a": {"models": ["mep"]}, "b": {"models": ["office"]}}])
rows = [[c["a"]["name"], c["a"]["guid"], c["b"]["name"], c["b"]["guid"], c["b"]["storey"], *(round(x, 3) for x in c["point"])]
        for c in report["tests"][0]["clashes"]]
with open(output("clashes.csv"), "w", encoding="utf-8-sig", newline="") as f:
    csv.writer(f).writerows([["A", "GlobalId A", "B", "GlobalId B", "Storey", "X", "Y", "Z"], *rows])
for r in rows:
    print(r[0], "-", r[2], "-", r[4])

check(sorted(r[4] for r in rows), ["Ground floor", "Level 1", "Level 2"])
