"""Find elements whose shape is empty

Need: Elements are in the tree but not in the 3D view, and nobody says why.
From: [Missing MappedRepresentation](https://github.com/Autodesk/revit-ifc/issues/1006)
"""
from usecase import check, model
import ifcnext

with ifcnext.open(model("questions/empty-mapped-shape.ifc")) as m:
    names = {r["id"]: r["name"] for r in m.elements(select=["id", "name"])}
    _, report = m.convert_bytes("glb")
broken = {names[e["id"]]: e["error"] for e in report["geometry"]["errors"]}
print(broken)

check(list(broken), ["M"])
