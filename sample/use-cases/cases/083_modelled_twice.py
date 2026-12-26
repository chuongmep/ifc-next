"""Find elements that are modelled twice

Need: A column was copied onto itself. The picture looks right, but every quantity counts double.
From: [Tekla IFC in Revit: duplicate elements](https://forums.autodesk.com/t5/revit-structure-forum/tekla-ifc-revit-duplicate-elements/m-p/11361915)
"""
from usecase import check, model, output
import ifcnext

twice = output("copied-column.ifc")
ifcnext.edit(model("office.ifc"), [  # the same column as Column 0, once more
    {"op": "column", "storey": "Ground floor", "at": [3500, 4000], "width": 300, "depth": 300, "height": 3000, "name": "Copy"},
], output=twice, overwrite=True)
with ifcnext.open(twice) as m:
    report = m.clash([{"name": "Duplicates", "kind": "duplicate"}])
pairs = [sorted([c["a"]["name"], c["b"]["name"]]) for c in report["tests"][0]["clashes"]]
print(pairs)

check(pairs, [["Column 0", "Copy"]])
