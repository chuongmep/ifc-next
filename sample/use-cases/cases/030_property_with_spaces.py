"""Filter on a property whose name has spaces

Need: Set names like Identity Data break the query language of other tools.
From: [Select similar: property name contains space](https://github.com/IfcOpenShell/IfcOpenShell/issues/7774)
"""
from usecase import check, model, output
import ifcnext

path = output("marked.ifc")
with ifcnext.open(model("office.ifc")) as m:
    door = next(m.elements(types=["IfcDoor"], where=["name=Door 001"], select=["id"]))["id"]
ifcnext.edit(model("office.ifc"), [{"op": "set_property", "element": door, "pset": "Identity Data", "name": "Type Mark", "value": "D-07"}],
             output=path, overwrite=True)
with ifcnext.open(path) as m:
    hits = [r["name"] for r in m.elements(where=["Identity Data.Type Mark=D-07"], select=["name"])]
print(hits)

check(hits, ["Door 001"])
