"""Move a construction schedule to Primavera P6

Need: The tasks are in the IFC file and the planner works in P6.
From: [4D BIM scheduling export as IFC?](https://forums.buildingsmart.org/t/4d-bim-scheduling-export-as-ifc/4686)
"""
from usecase import check, model, output
import ifcnext

path = output("schedule.xer")
report = ifcnext.convert(model("schedule.ifc"), path, overwrite=True)
rows = {t["name"]: t["rows"] for t in report["tables"]}
print(rows)

check([rows["TASK"], rows["TASKPRED"]], [3, 2])
