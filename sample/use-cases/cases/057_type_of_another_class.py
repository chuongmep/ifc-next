"""Find elements whose type has another class

Need: A furnishing element points to a furniture type of the wrong class, and the importer drops it.
From: [IfcFurnishingElement typed by IfcFurnitureType](https://github.com/Autodesk/revit-ifc/issues/1007)
"""
from usecase import check, model
import ifcnext

with ifcnext.open(model("questions/wrong-type-class.ifc")) as m:
    report = m.validate("quality", only=["quality.type"])
wrong = report["rules"][0]["failures"]
for w in wrong:
    print(f"#{w['id']} {w['name']} {w['message']}")

check([w["type"] for w in wrong], ["IFCFURNISHINGELEMENT"])
