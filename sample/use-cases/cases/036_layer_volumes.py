"""Split a wall volume over its layers

Need: The estimate needs the insulation and the concrete core of the outer walls apart.
From: [Wall material layers volume](https://www.github.com/IfcOpenShell/IfcOpenShell/discussions/3188)
"""
from usecase import check, model
import ifcnext

VOLUME = "Qto_WallBaseQuantities.NetVolume"
with ifcnext.open(model("office.ifc")) as m:
    walls = sum(r[VOLUME] for r in m.elements(types=["IfcWall"], where=["type_name=Exterior 300"], select=[VOLUME]))
    layers = {m.get_entity(int(e["args"][0][1:]))["args"][0]: e["args"][1] for e in m.entities("IfcMaterialLayer")}
whole = sum(layers.values())
split = {name: walls * t / whole for name, t in layers.items()}
for name, v in split.items():
    print(f"{v:8.3f} m3  {name}")

outer = (12.3 * 3 * 6 + 7.7 * 3 * 6 - 12 * 1.8 - 2.1) * 0.3
check(split["Mineral wool"], outer / 3)
