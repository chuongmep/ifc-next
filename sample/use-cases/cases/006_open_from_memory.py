"""Open a model that never touches the disk

Need: A web service gets an IFC file as an upload or from a database and must read it in memory.
From: [Exporting models data to DB in a reliable and useful manner](https://forums.buildingsmart.org/t/exporting-models-data-to-db-in-a-reliable-and-useful-manner/6034)
"""
from usecase import check, model
import ifcnext

with open(model("office.ifc"), "rb") as upload:
    data = upload.read()  # what a web framework hands you

with ifcnext.open_bytes(data, name="upload.ifc") as m:
    print(m.count(types=["IfcWall"]), "walls in", len(data), "bytes")
    check(m.count(types=["IfcWall"]), 15)
