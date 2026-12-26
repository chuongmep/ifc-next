"""Find what makes a model heavy

Need: 46 railings make a file of 523 MB. Which elements have the most triangles?
From: [IFC export issue: model size](https://forum.vectorworks.net/topic/133063-ifc-export-issue-model-size/)
"""
from usecase import check, model
import ifcnext

with ifcnext.open(model("buildingsmart/Infra-Bridge.ifc.gz")) as m:
    heavy = m.validate("quality", only=["quality.heavy"])["rules"][0]["failures"]
for h in heavy:
    print(f"{h['type'][3:].lower()} {h['name']}: {h['message']}")

check([h["type"] for h in heavy], ["IFCSIGN"] * 4)
