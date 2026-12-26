"""Notice a value whose unit is not declared

Need: A flow of 3, but the file never says in what: m3/s, m3/h or litres?
From: [Default for a derived unit that is not set in the file](https://forums.buildingsmart.org/t/what-is-the-default-for-a-derived-unit-that-isnt-set-in-the-file/5759)
"""
from usecase import check, model
import ifcnext

with ifcnext.open(model("questions/flow-without-unit.ifc")) as m:
    row = next(m.elements(where=["A.Flow?"], select=["props"]))["props"]["A"]
    fields = [f"A.{name}" for name in row]
    known = m.units(fields=fields)["fields"]
for field in fields:
    print(f"{field:8} {row[field[2:]]:>14.4f} {known.get(field, 'unit not declared')}")

check("A.Flow" in known, False)
check(known["A.Vol"], "m³")
