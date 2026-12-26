"""Check a model against an IDS file

Need: The client sent an IDS file. Which doors do not meet it?
From: [Facet optionality is not completely supported](https://github.com/IfcOpenShell/IfcOpenShell/issues/6323)
"""
from usecase import check, model
import ifcnext

with ifcnext.open(model("office.ifc")) as m, open(model("doors.ids"), encoding="utf-8") as ids:
    report = m.validate(ids.read())
failed = {}
for rule in report["rules"]:
    print(rule["status"].upper(), rule["name"])
    for f in rule["failures"]:
        failed.setdefault(rule["name"], []).append(f["name"])
        print("   ", f["name"], f["guid"])

check(failed, {"Every door has a fire rating": ["Door 201"]})
