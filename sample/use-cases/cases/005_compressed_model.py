"""Read a compressed model without unpacking it

Need: Models are too big for mail and shared folders, so they are kept as .ifc.gz.
From: [Reduce IFC file](https://community.graphisoft.com/t5/Collaboration-with-other/Reduce-IFC-file/td-p/605683)
"""
import os

from usecase import check, model
import ifcnext

path = model("buildingsmart/Infra-Bridge.ifc.gz")
with ifcnext.open(path) as m:
    info = m.info()
    piers = m.count(types=["IfcColumn"])
    print(f"{os.path.getsize(path) // 1024} kB on disk, {info['bytes'] // 1024} kB unpacked, {piers} pier stems")

check(piers, 7)
check(os.path.getsize(path) * 4 < info["bytes"], True)
