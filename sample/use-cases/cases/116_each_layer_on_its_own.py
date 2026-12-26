"""Count each layer of a wall with its own volume

Need: The takeoff gives the volume of the whole wall for every material in it, so the total is several times too large.
From: [Material takeoff counts all layers](https://forums.autodesk.com/t5/revit-architecture-forum/material-takeoff-counts-all-layers/m-p/5478598)
"""
from usecase import check, model
import ifcnext

with ifcnext.open(model("workshop.ifc")) as m:
    r = m.materials(types=["IfcWall"])
volume = {row["material"] or "(air)": row["volume"] for row in r["materials"]}
for name, v in volume.items():
    print(f"{name:14} {v:6.3f} m3")
walls = sum(e["volume"] for e in r["elements"])
print(f"{'together':14} {sum(volume.values()):6.3f} m3, the walls have {walls:.3f} m3")

area = 2 * 6 * 3  # the layers are on the type of the walls: 100 brick, 50 air, 100 wool, 50 brick
check(volume, {"Brick": area * 0.15, "Mineral wool": area * 0.1, "(air)": area * 0.05})
check(sum(volume.values()), walls)
