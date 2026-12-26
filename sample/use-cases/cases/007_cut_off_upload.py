"""Notice that a file was cut off

Need: An upload stopped half way. The file still opens, and half of the building is missing.
From: [cli: truncated and header-only IFC files parse successfully](https://github.com/LTplus-AG/ifc-lite/issues/5532)
"""
from usecase import check, model
import ifcnext

with open(model("office.ifc"), "rb") as f:
    data = f.read()
half = data[: data.index(b"\n", len(data) // 2) + 1]

warned = []
for name, content in [("whole", data), ("half", half)]:
    with ifcnext.open_bytes(content, name=name) as m:
        warnings = m.info().get("warnings", [])
        warned.append(bool(warnings))
        print(f"{name}: {m.count(types=['IfcWall'])} walls", *warnings, sep="\n  ")

check(warned, [False, True])
