"""Compute the map coordinates of a point

Need: Where on earth is this corner of the house? The surveyor wants east, north and height.
From: [IfcExport IfcProjectedCRS IfcMapConversion](https://forums.autodesk.com/t5/revit-architecture-forum/ifcexport-ifcprojectedcrs-ifcmapconversion/td-p/12560178)
Limit: No option applies the map conversion. The case does the calculation itself.
"""
from usecase import check, limit, meshes, model
import ifcnext

def to_map(m, point):
    """Metres in the model to east, north and height."""
    _, _, east, north, height, cos, sin, _ = next(m.entities("IfcMapConversion"))["args"]
    x, y, z = point
    return [east + x * cos - y * sin, north + x * sin + y * cos, height + z]


# buildingSMART put the same marker into every model of this scene
place = {}
for name in ["Building-Architecture.ifc", "Infra-Road.ifc"]:
    with ifcnext.open(model("buildingsmart/" + name)) as m:
        marker = next(iter(meshes(m, where=["name=geo-reference"]).values()))
        middle = [(a + b) / 2 for a, b in zip(marker.low, marker.high)]
        place[name] = to_map(m, middle)
    print(f"{name:26} model {[round(x, 2) for x in middle]}  map {[round(x, 2) for x in place[name]]}")
limit("`convert` and `clash` ignore the map conversion", False)

check(place["Building-Architecture.ifc"], place["Infra-Road.ifc"], 0.1)
