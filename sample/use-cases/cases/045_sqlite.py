"""Ask questions in SQL

Need: You want to keep models in a database and query them with SQL, with no server.
From: [Storing IFC models with SQLite](https://forums.buildingsmart.org/t/storing-ifc-models-with-sqlite/2404)
"""
import sqlite3

from usecase import check, model, output
import ifcnext

path = output("office.sqlite")
with ifcnext.open(model("office.ifc")) as m:
    m.convert(path, overwrite=True)
db = sqlite3.connect(path)
rows = db.execute("""
    SELECT storey, type, count(*) FROM elements
    WHERE type IN ('IFCDOOR', 'IFCWINDOW') GROUP BY storey, type ORDER BY storey, type
""").fetchall()
db.close()
for row in rows:
    print(row)

check(rows[0], ("Ground floor", "IFCDOOR", 2))
check(sum(r[2] for r in rows), 16)
