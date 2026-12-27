"""Find elements that are only lines

Need: Survey strings and centre lines have no volume, and they are missing in the 3D file.
From: [Imported IFC shows strings and points white](https://forums.autodesk.com/t5/navisworks-forum/imported-ifc-shows-strings-and-points-white/m-p/13733076)
"""
from usecase import check, meshes, model
import ifcnext

with ifcnext.open(model("questions/survey-line.ifc")) as m:
    placed = {r["id"]: r["name"] for r in m.elements(where=["container?"], select=["id", "name"])}
    drawn = meshes(m)
    _, report = m.convert_bytes("glb")
missing = [name for i, name in placed.items() if i not in drawn]
print("not in the 3D file:", missing)
for w in report["warnings"]:
    print("warning:", w)

check([missing, len(report["warnings"])], [["E"], 1])
