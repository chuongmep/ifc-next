"""Update properties from a table

Need: The fire engineer returns a table with new ratings. Put them into the model by GlobalId.
From: [How can I update specific property set values in IFC?](https://community.safe.com/transformers-9/how-can-i-update-change-specific-propertyset-values-ifc-26409)
"""
import csv

from usecase import check, model, output
import ifcnext

table, path = output("ratings.csv"), output("new-ratings.ifc")
with ifcnext.open(model("office.ifc")) as m, open(table, "w", newline="", encoding="utf-8") as f:
    csv.writer(f).writerows([["GlobalId", "FireRating"]] + [[r["guid"], "EI60"] for r in m.elements(types=["IfcDoor"], select=["guid"])])

with open(table, newline="", encoding="utf-8") as f:
    ops = [{"op": "set_property", "element": r["GlobalId"], "pset": "Pset_DoorCommon", "name": "FireRating", "value": r["FireRating"]}
           for r in csv.DictReader(f)]
ifcnext.edit(model("office.ifc"), ops, output=path, overwrite=True)
with ifcnext.open(path) as m:
    rows = m.group(by="Pset_DoorCommon.FireRating", types=["IfcDoor"])["rows"]
print(rows)

check([(r["keys"][0], r["count"]) for r in rows], [("EI60", 4)])
