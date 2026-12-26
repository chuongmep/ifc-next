"""Tell whether a model knows its place on the map

Need: Before you combine models you must know which of them have a map position at all.
From: [Use of SURVEY POINT in AC29](https://community.graphisoft.com/t5/Collaboration-with-other/use-of-SURVEY-POINT-in-AC29/td-p/683840)
Limit: `info` does not tell the map position. It has to be read from the raw entities.
"""
from usecase import check, limit, model
import ifcnext

found = {}
for path in ["office.ifc", "buildingsmart/Building-Architecture.ifc", "buildingsmart/Infra-Road.ifc"]:
    with ifcnext.open(model(path)) as m:
        crs = [e["args"][0] for e in m.entities("IfcProjectedCRS")]
        found[path.split("/")[-1]] = crs[0] if crs and m.count(types=["IfcMapConversion"]) else None
        told = any("crs" in key or "georef" in key for key in m.info())
for name, crs in found.items():
    print(f"{name:28} {crs or 'no map position'}")
limit("info() says nothing about the map position", told)

check(list(found.values()), [None, "EPSG:32760", "EPSG:32760"])
