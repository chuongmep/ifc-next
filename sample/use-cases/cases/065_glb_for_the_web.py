"""Turn a model into glTF for a web viewer

Need: You want to show the building in three.js or any glTF viewer.
From: [Converting IFC format to glTF](https://community.khronos.org/t/converting-ifc-format-to-gltf/107091)
"""
from usecase import check, model, output
import ifcnext

path = output("house.glb")
with ifcnext.open(model("buildingsmart/Building-Architecture.ifc")) as m:
    report = m.convert(path, overwrite=True)
print(report["geometry"]["products"], "elements,", report["geometry"]["triangles"], "triangles,", report["bytes"] // 1024, "kB")

check(report["geometry"]["failed"], 0)
check(open(path, "rb").read(4), b"glTF")
