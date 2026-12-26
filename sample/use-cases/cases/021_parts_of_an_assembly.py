"""List the parts of a steel assembly

Need: The workshop wants each assembly mark with its beam and plates.
From: [IFC exported from Tekla creates duplicate elements when linked in Revit](https://forums.autodesk.com/t5/revit-architecture-forum/ifc-exported-from-tekla-when-bind-link-in-revit-creates/m-p/12680967)
"""
from usecase import check, model
import ifcnext

with ifcnext.open(model("steel.ifc")) as m:
    parts = {}

    def walk(nodes):
        for n in nodes:
            if n["type"] == "IFCELEMENTASSEMBLY":
                parts[n["name"]] = [c["name"] for c in n["children"]]
            walk(n["children"])

    walk(m.tree())
for mark, names in parts.items():
    print(mark, names)

check(parts, {"B1": ["IPE300", "PL20", "PL20"], "B2": ["IPE300", "PL20", "PL20"]})
