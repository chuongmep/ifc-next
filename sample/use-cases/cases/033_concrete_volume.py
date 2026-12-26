"""Add up the concrete of the whole building

Need: One number for all slabs, columns and footings, not one per category.
From: [Concrete volume](https://forums.autodesk.com/t5/revit-architecture-forum/concrete-volume/m-p/8594268)
"""
from usecase import check, model
import ifcnext

VOLUMES = ["Qto_SlabBaseQuantities.NetVolume", "Qto_ColumnBaseQuantities.NetVolume"]
with ifcnext.open(model("office.ifc")) as m:
    rows = m.group(by="type", where=["material=Concrete C30/37"], sum=VOLUMES)["rows"]
volume = {r["keys"][0]: sum(r["sums"]) for r in rows}
for kind, v in volume.items():
    print(f"{kind:10} {v:8.3f} m3")
print(f"total      {sum(volume.values()):8.3f} m3")

check(sum(volume.values()), 3 * (12.3 * 8.3 * 0.2 + 0.3 * 0.3 * 3))
