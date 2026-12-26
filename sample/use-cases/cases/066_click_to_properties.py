"""Show properties when the user clicks a mesh

Need: In three.js you click a mesh. Which IFC element is it, and what are its properties?
From: [IFC loader with three.js](https://discourse.threejs.org/t/ifc-loader-with-threejs/67600)
"""
import json
import struct

from usecase import check, model
import ifcnext

with ifcnext.open(model("office.ifc")) as m:
    glb, _ = m.convert_bytes("glb", types=["IfcDoor"])
    size = struct.unpack_from("<I", glb, 12)[0]
    nodes = json.loads(glb[20:20 + size])["nodes"]
    clicked = nodes[0]  # node.name is the GlobalId, node.extras.id the id in the file
    record = next(m.elements(where=[f"guid={clicked['name']}"], select=["id", "name", "props"]))
print(clicked["extras"], "->", record["props"])

check(record["id"], clicked["extras"]["id"])
