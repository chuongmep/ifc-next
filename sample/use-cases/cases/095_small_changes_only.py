"""Change one value and nothing else

Need: A tool rewrote every number in the file, so version control shows a thousand changes.
From: [Bonsai/IfcOpenShell rewrites all float values](https://github.com/IfcOpenShell/IfcOpenShell/issues/7696)
"""
from usecase import check, model, output
import ifcnext

path = output("one-change.ifc")
source = model("buildingsmart/Building-Architecture.ifc")
with ifcnext.open(source) as m:
    wall = next(m.elements(types=["IfcWall"], select=["id"]))["id"]
ifcnext.edit(source, [{"op": "set_attribute", "id": wall, "attribute": "Tag", "value": "W-01"}], output=path, overwrite=True)
with open(source, "rb") as a, open(path, "rb") as b:
    old, new = a.read().split(b"\n"), b.read().split(b"\n")
lines = [k + 1 for k, (x, y) in enumerate(zip(old, new)) if x != y]
print(f"{len(lines)} of {len(old)} lines changed")

check([len(lines), len(old) - len(new)], [1, 0])
