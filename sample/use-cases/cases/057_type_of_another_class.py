"""Find elements whose type has another class

Need: A furnishing element points to a furniture type of the wrong class, and the importer drops it.
From: [IfcFurnishingElement typed by IfcFurnitureType](https://github.com/Autodesk/revit-ifc/issues/1007)
Limit: `validate` against the schema does not report such pairs. The case compares the names.
"""
from usecase import check, limit, model
import ifcnext

wrong = []
with ifcnext.open(model("questions/wrong-type-class.ifc")) as m:
    kind = {r["id"]: r["type"] for r in m.elements(select=["id", "type"])}
    for rel in m.entities("IfcRelDefinesByType"):
        type_class = kind[int(rel["args"][5][1:])]
        for ref in rel["args"][4]:
            element = kind[int(ref[1:])]
            if type_class not in (element + "TYPE", element + "STYLE"):
                wrong.append((element, type_class))
    limit("the schema check passes this file", not m.validate("schema")["ok"])
print(wrong)

check(wrong, [("IFCFURNISHINGELEMENT", "IFCFURNITURETYPE")])
