fields = ["Qto_WallBaseQuantities.Length", "Pset_WallCommon.FireRating"]
unit = m.units(fields)["fields"]  # {"Qto_WallBaseQuantities.Length": "mm"}: text has no unit
for w in m.elements(types=["IfcWall"], select=["name", *fields]):
    for f in fields:
        print(w["name"], f, "=", w[f])                                 # without unit
        print(w["name"], f, "=", f"{w[f]} {unit.get(f, '')}".strip())  # with unit

print("length unit:", m.units()["project"]["LENGTHUNIT"])
