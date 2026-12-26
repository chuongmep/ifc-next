"""Find misspelt standard properties

Need: GrossFootprintArea or GrossFootPrintArea? One letter decides whether anybody can read it.
From: [GrossFootprintArea spelling in IFC4X3](https://github.com/Autodesk/revit-ifc/issues/1024)
"""
from usecase import check, model
import ifcnext

report = ifcnext.validate(model("questions/wrong-quantities.ifc"), "schema")
hints = [f["message"] for r in report["rules"] if r["severity"] == "warning" for f in r["failures"]]
print(*hints, sep="\n")

check(len(hints), 1)
check('did you mean "GrossFootPrintArea"' in hints[0], True)
