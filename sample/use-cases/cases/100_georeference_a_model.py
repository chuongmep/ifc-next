"""Give a model its place on the map

Need: The model was drawn at zero. The surveyor sends the coordinates of that point.
From: [Geolocation Management of IFC Files in Bonsai](https://community.osarch.org/discussion/2999)
"""
from usecase import check, model, output
import ifcnext

path = output("on-the-map.ifc")
with ifcnext.Editor(model("office.ifc")) as editor:
    editor.set_map_position("EPSG:32760", east=729013.35, north=9063992.68, height=1.3, rotation=15)
    editor.save(path, overwrite=True)

with ifcnext.open(path) as m:
    place = m.info()["map_position"]
    corner = m.to_map([[10, 0, 0]])[0]
    ok = m.validate("schema")["ok"]
print(place["crs"], "origin", [place["east"], place["north"], place["height"]], "turned by", place["rotation"])
print("10 m along the x axis:", [round(x, 2) for x in corner], "passes the schema check:", ok)

check([place["east"], place["north"], place["height"], place["rotation"], ok], [729013.35, 9063992.68, 1.3, 15, True])
check(corner, [729023.01, 9063995.27, 1.3], 0.01)
