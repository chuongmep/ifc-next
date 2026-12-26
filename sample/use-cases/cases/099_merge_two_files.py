"""Merge two models into one file

Need: The client wants one IFC file for the whole building, not one per discipline.
From: [IFC import and merge](https://community.osarch.org/discussion/447)
Limit: There is no merge. The models can be read, clashed and exported side by side.
"""
from usecase import check, limit, model, output
import ifcnext

total = 0
for name in ["office.ifc", "mep.ifc"]:
    with ifcnext.open(model(name)) as m:
        count = m.count(where=["container?"])
        m.convert(output(name.replace(".ifc", ".glb")), overwrite=True)
    print(f"{name}: {count} elements, 3D file for the common view written")
    total += count
about = ifcnext.version()
operations = set(about["static_ops"] + about["writer_ops"] + about["editor_ops"])
limit("no operation joins two IFC files", "merge" in operations)

check(total, 49 + 10)  # the 10 include the four ports of the pipes
