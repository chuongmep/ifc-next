"""Load elements into PostgreSQL

Need: You keep project data in PostgreSQL and need the elements as rows.
From: [Transfer data from IFC file to PostgreSQL database](https://community.safe.com/data-7/transfer-data-from-ifc-file-to-postgresql-database-9806)
"""
import json

from usecase import check, model, output
import ifcnext

path = output("elements.copy.tsv")
count = 0
with ifcnext.open(model("office.ifc")) as m, open(path, "w", encoding="utf-8", newline="\n") as f:
    for r in m.elements(where=["container?"], select=["guid", "type", "name", "storey", "props"]):
        cells = [r["guid"], r["type"], r["name"], r["storey"], json.dumps(r["props"], ensure_ascii=False)]
        cells = [str(c).replace("\\", "\\\\").replace("\t", " ").replace("\n", " ") if c is not None else r"\N" for c in cells]
        f.write("\t".join(cells) + "\n")
        count += 1
print(count, "rows. In psql:")
print("  CREATE TABLE element (guid text PRIMARY KEY, type text, name text, storey text, props jsonb);")
print(r"  \copy element FROM 'elements.copy.tsv'")

check(count, 15 + 3 + 3 + 6 + 4 + 12 + 6)  # walls, slabs, columns, desks, doors, windows, rooms
