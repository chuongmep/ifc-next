"""Add up two models that have different units

Need: One model is in millimetres, the other in feet, and the numbers must not be mixed.
From: [IFC import: handling of length units](https://forum.bricsys.com/discussion/34175/ifc-import-handling-of-length-units)
"""
from usecase import check, model
import ifcnext

FIELD = "Qto_SlabBaseQuantities.NetArea"
SQUARE_METRES = {"m²": 1, "ft²": 0.3048**2}
total = numbers = 0
for name in ["workshop.ifc", "cabin.ifc"]:
    with ifcnext.open(model(name)) as m:
        unit = m.units(fields=[FIELD])["fields"][FIELD]
        area = m.group(by=[], types=["IfcSlab"], where=["name~floor"], sum=[FIELD])["rows"][0]["sums"][0]
    print(f"{name:14} {area:7.2f} {unit} = {area * SQUARE_METRES[unit]:6.2f} m2")
    numbers += area
    total += area * SQUARE_METRES[unit]
print(f"floors together: {total:.2f} m2 (the bare numbers would give {numbers:.0f})")

check(total, 6 * 4 + 20 * 12 * 0.3048**2)
