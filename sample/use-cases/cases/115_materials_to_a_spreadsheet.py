"""Put the materials of every element in a spreadsheet

Need: One row for each layer or part of an element, with its thickness and volume.
From: [BBIM spreadsheet import and export: material extraction](https://community.osarch.org/discussion/comment/18071/)
"""
import csv

from usecase import check, model, output
import ifcnext

path = output("materials.csv")
with ifcnext.open(model("workshop.ifc")) as m, open(path, "w", encoding="utf-8-sig", newline="") as f:
    table = csv.writer(f)
    table.writerow(["GlobalId", "Name", "Storey", "Material", "Part", "Thickness mm", "Volume m3"])
    for e in m.materials()["elements"]:
        for p in e["parts"]:
            thick = round(p["thickness"] * 1000, 3) if p["thickness"] else ""
            table.writerow([e["guid"], e["name"], e["storey"], p["material"] or "", p["name"] or "", thick, "" if p["volume"] is None else round(p["volume"], 4)])
with open(path, encoding="utf-8-sig", newline="") as f:
    rows = list(csv.reader(f))
for row in rows[:5]:
    print("; ".join(row[1:]))

check(rows[1][1:], ["Cavity wall 0", "Ground floor", "Brick", "Outer leaf", "100.0", "1.8"])
check(len(rows), 1 + 2 * 4 + 1 + 2 + 1 + 2)
