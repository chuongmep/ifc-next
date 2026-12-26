"""Compare doors in metres with walls in millimetres

Need: The project is in millimetres, but the exporter wrote the sizes of the doors in metres.
From: [Units for quantities](https://community.osarch.org/discussion/comment/23117/)
"""
from usecase import check, model
import ifcnext

WIDTH = "Qto_DoorBaseQuantities.Width"
with ifcnext.open(model("mixed-units.ifc")) as m:
    unit = m.units(fields=[WIDTH])["fields"][WIDTH]
    doors = {r["name"]: r[WIDTH] for r in m.elements(types=["IfcDoor"], select=["name", WIDTH])}
    narrow = [r["name"] for r in m.elements(types=["IfcDoor"], where=[f"{WIDTH}<850"], select=["name"])]
    raw = [e["args"][3] for e in m.entities("IfcQuantityLength") if e["args"][0] == "Width"]
print(f"in the file: {raw}")
print(f"compared:    {doors} {unit}")
print(f"narrower than 850 {unit}: {narrow}")

check(sorted(raw), [0.9, 800])
check(doors, {"Door in metres": 900.0, "Door in millimetres": 800.0}, 1e-6)
check(narrow, ["Door in millimetres"])
