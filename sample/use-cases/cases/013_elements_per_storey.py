"""Count the elements of each storey

Need: You want to know how many walls, doors and windows are on each floor.
From: [Link IfcWalls with IfcBuildingStorey](https://community.osarch.org/discussion/comment/26795/)
"""
from usecase import check, model
import ifcnext

with ifcnext.open(model("office.ifc")) as m:
    rows = m.group(by=["storey", "type"], types=["IfcWall", "IfcDoor", "IfcWindow"])["rows"]
    counts = {tuple(r["keys"]): r["count"] for r in rows}
    for (storey, kind), n in sorted(counts.items()):
        print(f"{storey:14} {kind:10} {n}")

check(counts[("Ground floor", "IFCDOOR")], 2)
check(counts[("Level 2", "IFCWINDOW")], 4)
check(sum(counts.values()), 15 + 4 + 12)
