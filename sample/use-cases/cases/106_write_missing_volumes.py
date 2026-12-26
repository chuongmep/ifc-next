"""Write the volumes a file does not have into the file

Need: A takeoff program shows 0 for every element that has no quantities.
From: [Having trouble getting quantification information from .IFC file](https://forums.autodesk.com/t5/navisworks-forum/having-trouble-getting-quantification-information-from-ifc-file/td-p/6230329)
"""
from usecase import check, model, output
import ifcnext

path = output("with-volumes.ifc")
with ifcnext.open(model("workshop.ifc")) as m:
    measured = [e for e in m.materials()["elements"] if e["source"] == "shape"]
# volumes of materials() are in m3: this file has them in m3 too (see case 113 for other units)
ops = [{"op": "set_quantity", "element": e["id"], "qto": "Measured", "quantities": {"NetVolume": {"type": "volume", "value": e["volume"]}}}
       for e in measured]
ifcnext.edit(model("workshop.ifc"), ops, output=path, overwrite=True)
with ifcnext.open(path) as m:
    written = {r["name"]: r["Measured.NetVolume"] for r in m.elements(where=["Measured.NetVolume?"], select=["name", "Measured.NetVolume"])}
print(written)

check(written, {"Window": 1.5 * 0.1 * 1.2, "Workbench": 2.0 * 0.8 * 0.9})
