"""Cut one storey out of a model

Need: The contractor of Level 1 needs only that floor, as IFC and not as a mesh.
From: [Safely split an IFC](https://community.osarch.org/discussion/106)
Limit: The shapes of deleted elements stay in the file, so it does not get as small as it could.
"""
import os

from usecase import check, limit, meshes, model, output
import ifcnext

path = output("level-1.ifc")
with ifcnext.open(model("office.ifc")) as m:
    others = [r["id"] for r in m.elements(select=["id", "type", "storey"])
              if r["storey"] not in (None, "Level 1") and r["type"] != "IFCBUILDINGSTOREY"]
    before = len(meshes(m, types=["IfcWall"]))
ifcnext.edit(model("office.ifc"), [{"op": "delete_element", "ids": others}], output=path, overwrite=True)
with ifcnext.open(path) as m:
    storeys = {r["storey"] for r in m.elements(types=["IfcWall", "IfcDoor", "IfcSlab"], select=["storey"])}
    walls = m.count(types=["IfcWall"])
    solids = m.count(types=["IfcExtrudedAreaSolid"])
print(storeys, f"{walls} of {before} walls, {os.path.getsize(path)} of {os.path.getsize(model('office.ifc'))} bytes")
limit(f"{solids} solids are left for {walls} walls and a few other elements", solids < 30)

check([storeys, walls], [{"Level 1"}, 5])
