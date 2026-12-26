"""Export a door list that opens right in Excel

Need: The CSV shows broken accents in Excel, and you want only the columns you need.
From: [Are there any instructions on using IfcCSV as a standalone script?](https://www.github.com/IfcOpenShell/IfcOpenShell/discussions/3266)
"""
import csv

from usecase import check, model, output
import ifcnext

path = output("doors.csv")
with ifcnext.open(model("office.ifc")) as m:
    m.convert(path, types=["IfcDoor"], select=["guid", "name", "storey", "type_name", "Pset_DoorCommon.FireRating"], for_excel=True, overwrite=True)
with open(path, encoding="utf-8-sig", newline="") as f:
    rows = list(csv.DictReader(f))
for r in rows:
    print(r)

check([r["name"] for r in rows], ["Front door", "Door 001", "Door 101", "Door 201"])
check(open(path, "rb").read(3), b"\xef\xbb\xbf")  # the mark Excel needs to see UTF-8
