"""Find elements that are only lines

Need: Survey strings and centre lines have no volume, and they are missing in the 3D file.
From: [Imported IFC shows strings and points white](https://forums.autodesk.com/t5/navisworks-forum/imported-ifc-shows-strings-and-points-white/m-p/13733076)
Limit: Elements made only of curves are left out of the 3D formats, and the report does not say so.
"""
from usecase import check, limit, meshes, model
import ifcnext

with ifcnext.open(model("questions/survey-line.ifc")) as m:
    placed = {r["id"]: r["name"] for r in m.elements(where=["container?"], select=["id", "name"])}
    drawn = meshes(m)
    _, report = m.convert_bytes("glb")
missing = [name for i, name in placed.items() if i not in drawn]
print("not in the 3D file:", missing)
limit("the report counts no failure and gives no warning", bool(drawn or report["warnings"] or report["geometry"]["warnings"]))

check(missing, ["E"])
