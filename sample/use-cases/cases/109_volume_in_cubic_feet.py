"""Add up volumes when some are in cubic feet

Need: A metric project whose exporter wrote one volume in cubic feet: a plain sum is 36 times too large.
From: [IFC exporting volume as cubic feet](https://forums.autodesk.com/t5/revit-structure-forum/ifc-exporting-volume-as-cubic-feet/td-p/12979496)
"""
from usecase import check, model
import ifcnext

VOLUME = "Qto_SlabBaseQuantities.NetVolume"
with ifcnext.open(model("mixed-units.ifc")) as m:
    raw = sum(e["args"][3] for e in m.entities("IfcQuantityVolume"))
    row = m.group(types=["IfcSlab"], sum=[VOLUME], by=[])["rows"][0]
    unit = m.units(fields=[VOLUME])["fields"][VOLUME]
print(f"numbers of the file added up: {raw:.2f}")
print(f"with their units: {row['sums'][0]:.3f} {unit}")

check(row["sums"][0], 2 * 6 * 4 * 0.2, 1e-6)
