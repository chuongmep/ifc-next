"""Tell whether a model knows its place on the map

Need: Before you combine models you must know which of them have a map position at all.
From: [Use of SURVEY POINT in AC29](https://community.graphisoft.com/t5/Collaboration-with-other/use-of-SURVEY-POINT-in-AC29/td-p/683840)
"""
from usecase import check, model
import ifcnext

found = {}
for path in ["office.ifc", "buildingsmart/Building-Architecture.ifc", "buildingsmart/Infra-Road.ifc"]:
    with ifcnext.open(model(path)) as m:
        found[path.split("/")[-1]] = m.info().get("map_position", {}).get("crs")
for name, crs in found.items():
    print(f"{name:28} {crs or 'no map position'}")

check(list(found.values()), [None, "EPSG:32760", "EPSG:32760"])
