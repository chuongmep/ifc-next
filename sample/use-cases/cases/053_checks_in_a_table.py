"""Let the BIM manager write checks in a table

Need: The person who knows the rules does not write code. A table in Excel or CSV is enough.
From: [In general: where are requirements mapped in the IFC?](https://forums.buildingsmart.org/t/in-general-where-are-requirements-mapped-in-the-ifc/2413)
"""
from usecase import check, model, output
import ifcnext

path = output("checks.csv")
with open(path, "w", encoding="utf-8") as f:
    f.write("Rule ID,Rule name,Severity,Logic,Property,Predicate,Value\n"
            "CK-01,Walls have a fire rating,error,WHERE,Class,equals,IfcWall\n"
            ",,,CHECK,Pset_WallCommon.FireRating,exists,\n"
            "CK-02,Doors have a fire rating,error,WHERE,Class,equals,IfcDoor\n"
            ",,,CHECK,Pset_DoorCommon.FireRating,exists,\n")
with ifcnext.open(model("office.ifc")) as m:
    report = m.validate(None, rules_file=path)
result = {r["name"]: r["failed"] for r in report["rules"]}
print(result)

check(result, {"Walls have a fire rating": 0, "Doors have a fire rating": 1})
