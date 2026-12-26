"""Tell which IFC version a file is

Need: You get models from several offices and must know which IFC version each one is before you open it.
From: [IFC Schema Identifier](https://forums.buildingsmart.org/t/ifc-schema-identifier/4802)
"""
from usecase import check, model
import ifcnext

found = {}
for name in ["Building-Architecture-IFC2X3.ifc", "Building-Architecture-IFC4.ifc", "Building-Architecture.ifc"]:
    with ifcnext.open(model("buildingsmart/" + name)) as m:
        found[name] = m.info()["schema"]
        print(f"{name:40} {found[name]}")

check(list(found.values()), ["IFC2X3", "IFC4", "IFC4X3_ADD2"])
