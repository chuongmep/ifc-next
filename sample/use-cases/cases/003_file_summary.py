"""Get a summary of a file you have never seen

Need: Before you spend time on a model you want its size, units and the kinds of objects in it.
From: [Feature request: add command for a file summary](https://github.com/IfcOpenShell/IfcOpenShell/issues/2183)
"""
from usecase import check, model
import ifcnext

with ifcnext.open(model("office.ifc")) as m:
    info = m.info()
    print(info["schema"], info["entities"], "entities,", info["bytes"] // 1024, "kB")
    print("units:", m.units()["project"])
    kinds = {r["keys"][0]: r["count"] for r in m.group(by="type")["rows"]}
    for kind, n in kinds.items():
        print(f"{n:5} {kind}")

check([kinds["IFCWALL"], kinds["IFCDOOR"], kinds["IFCWINDOW"], kinds["IFCSPACE"]], [15, 4, 12, 6])
