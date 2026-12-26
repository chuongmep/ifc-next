"""Notice a model that is a thousand times too large

Need: The exporter wrote millimetres and declared metres, or metres and declared feet.
From: [Ifc export wrong scale](https://forums.sketchup.com/t/ifc-export-wrong-scale/212339)
"""
from usecase import check, model, output
import ifcnext

path = output("wrong-scale.ifc")
with open(model("workshop.ifc"), encoding="utf-8") as f:
    text = f.read()
with open(path, "w", encoding="utf-8") as f:
    f.write(text.replace(".LENGTHUNIT.,.MILLI.,.METRE.", ".LENGTHUNIT.,$,.METRE."))

# convert() reads the number in the unit the file declares, so one rule fits every model
RULES = ["IfcWall: convert([Qto_WallBaseQuantities.Height], 'm') > 1 and convert([Qto_WallBaseQuantities.Height], 'm') < 12"]
bad = {}
for name in [model("workshop.ifc"), model("cabin.ifc"), path]:
    with ifcnext.open(name) as m:
        bad[name] = m.validate(RULES)["summary"]["issues"]
    print(f"{bad[name]} walls with an unlikely height in {name.replace(chr(92), '/').split('/')[-1]}")

check(list(bad.values()), [0, 0, 2])
