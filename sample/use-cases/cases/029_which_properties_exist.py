"""See which properties the model really has

Need: You mapped 40 properties in the exporter and some never arrive.
From: [Missing properties with custom property set mapping file](https://community.osarch.org/discussion/2668/missing-properties-when-exporting-ifc-from-revit-using-custom-property-set-mapping-txt-file)
"""
from usecase import check, model
import ifcnext

wanted = ["Pset_DoorCommon.FireRating", "Pset_DoorCommon.IsExternal", "Pset_DoorCommon.AcousticRating"]
with ifcnext.open(model("office.ifc")) as m:
    total = m.count(types=["IfcDoor"])
    have = {f["field"]: f["count"] for f in m.call("fields", types=["IfcDoor"])["properties"]}
for name in wanted:
    print(f"{name:32} {have.get(name, 0)} of {total} doors")

check([have.get(name, 0) for name in wanted], [3, 4, 0])
