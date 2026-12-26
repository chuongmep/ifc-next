"""Export a storey to OBJ

Need: The visualiser wants one floor of the building in a format every program reads.
From: [Convert IFC to OBJ](https://community.safe.com/data-7/convert-ifc-to-obj-15152)
"""
from usecase import check, model, output
import ifcnext

path = output("level-1.obj")
with ifcnext.open(model("office.ifc")) as m:
    report = m.convert(path, where=["storey=Level 1"], overwrite=True)
print(report["geometry"]["products"], "elements in", report["files"])

heights = [float(line.split()[3]) for line in open(path, encoding="utf-8") if line.startswith("v ")]
check([min(heights), max(heights)], [3.0, 6.2])  # slab under the floor to the top of the walls
