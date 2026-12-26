"""List elements by classification code

Need: The client wants everything with an Uniclass code, and a list of what has none.
From: [How to export IfcClassificationReference data to CSV](https://community.osarch.org/discussion/1848/)
"""
from usecase import check, model
import ifcnext

with ifcnext.open(model("office.ifc")) as m:
    rows = m.group(by="classification", types=["IfcWall", "IfcSlab"])["rows"]
    codes = {r["keys"][0] or "no code": r["count"] for r in rows}
    outer = m.count(where=["classification=EF_25_10_25"])
print(codes)

check(codes, {"EF_25_10_25": 12, "EF_25_10_40": 3, "no code": 3})
check(outer, 12)
