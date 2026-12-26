"""Keep the colour, wherever the exporter put it

Need: One program colours the shape, another the material, and half of the model turns grey.
From: [Where and how will my colors be saved in IFC?](https://forums.buildingsmart.org/t/where-and-how-will-my-colors-be-saved-in-ifc/1806)
"""
import json
import struct

from usecase import check, model
import ifcnext

colours = {}
for name in ["colour-on-shape", "colour-on-material"]:
    with ifcnext.open(model(f"questions/{name}.ifc")) as m:
        glb, _ = m.convert_bytes("glb")
    size = struct.unpack_from("<I", glb, 12)[0]
    colours[name] = json.loads(glb[20:20 + size])["materials"][0]["pbrMetallicRoughness"]["baseColorFactor"]
print(colours)

check(list(colours.values()), [[1, 0, 0, 1], [1, 0, 0, 1]])
