"""Find what makes a model heavy

Need: 46 railings make a file of 523 MB. Which elements have the most triangles?
From: [IFC export issue: model size](https://forum.vectorworks.net/topic/133063-ifc-export-issue-model-size/)
Limit: No command lists triangles per element or per class. The case counts them.
"""
from usecase import check, limit, meshes, model
import ifcnext

from collections import Counter

with ifcnext.open(model("buildingsmart/Infra-Bridge.ifc.gz")) as m:
    kind = {r["id"]: (r["type"], r["name"]) for r in m.elements(select=["id", "type", "name"])}
    weight = Counter()
    for i, shape in meshes(m).items():
        weight[kind[i]] += len(shape.triangles)
whole = sum(weight.values())
for (type_, name), n in weight.most_common(5):
    print(f"{n / whole:5.0%} {n:6}  {type_[3:].lower()}: {name}")
limit("no built in list of the heaviest elements", False)

check(whole > 10000, True)
