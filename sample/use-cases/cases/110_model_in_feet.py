"""Read a model that is in feet as metric quantities

Need: The architect works in feet, the contractor orders in cubic metres and cubic yards.
From: [Export to IFC: imperial units?](https://forums.autodesk.com/t5/revit-architecture-forum/export-to-ifc-imperial-units/td-p/6466031)
"""
from usecase import check, model
import ifcnext

FIELDS = ["Qto_SlabBaseQuantities.NetArea", "Qto_SlabBaseQuantities.NetVolume", "Qto_SlabBaseQuantities.Width"]
METRIC = {"ft": 0.3048, "ft²": 0.3048**2, "ft³": 0.3048**3}
with ifcnext.open(model("cabin.ifc")) as m:
    unit = m.units(fields=FIELDS)["fields"]
    slab = next(m.elements(types=["IfcSlab"], select=FIELDS))
    takeoff = {r["material"]: r["volume"] for r in m.materials(list=False)["materials"]}
for f in FIELDS:
    print(f"{f}: {slab[f]} {unit[f]} = {slab[f] * METRIC[unit[f]]:.3f}")
concrete = takeoff["Concrete C25/30"]  # materials() always answers in m3
print(f"concrete: {concrete:.3f} m3 = {concrete / 0.9144**3:.2f} cubic yards")

check(unit, dict(zip(FIELDS, ["ft²", "ft³", "ft"])))
check(slab[FIELDS[1]] * METRIC["ft³"], concrete, 1e-6)
check(concrete / 0.9144**3, 20 * 12 * 0.75 / 27, 1e-6)
