"""Know the unit of a value

Need: A length of 2700: is it millimetres? The answer is in the units of the file.
From: [Unit measure does not show up with some quantity type](https://github.com/IfcOpenShell/IfcOpenShell/issues/2207)
"""
from usecase import check, model
import ifcnext

FIELDS = ["Qto_BeamBaseQuantities.Length", "Qto_BeamBaseQuantities.NetVolume"]
with ifcnext.open(model("buildingsmart/Building-Structural.ifc")) as m:
    unit = m.units(fields=FIELDS)["fields"]
    beam = next(m.elements(types=["IfcBeam"], select=["name"] + FIELDS))
for field in FIELDS:
    print(f"{field}: {beam[field]:.3f} {unit[field]}")

check(unit, dict(zip(FIELDS, ["mm", "m³"])))
