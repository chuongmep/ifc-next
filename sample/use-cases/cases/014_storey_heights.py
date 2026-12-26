"""List storeys with elevation and height

Need: You need the level of each floor and the height from one floor to the next.
From: [How to know IfcSpace level floor](https://community.safe.com/transformers-9/how-to-know-ifcspace-level-floor-8474)
"""
from usecase import check, model
import ifcnext

with ifcnext.open(model("office.ifc")) as m:
    # IfcBuildingStorey: Name is attribute 2, Elevation is attribute 9
    storeys = sorted((e["args"][9], e["args"][2]) for e in m.entities("IfcBuildingStorey"))
    unit = m.units()["project"]["LENGTHUNIT"]

heights = [upper[0] - lower[0] for lower, upper in zip(storeys, storeys[1:])]
for (level, name), height in zip(storeys, heights + [None]):
    print(f"{name:14} {level:6.0f} {unit}", f"  {height:.0f} to the next" if height else "")

check([level for level, _ in storeys], [0.0, 3200.0, 6400.0])
