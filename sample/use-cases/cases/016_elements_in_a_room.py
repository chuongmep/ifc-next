"""List what stands in a room

Need: You need the furniture and equipment inside each room.
From: [IfcSpaces unexpectedly embed other objects](https://community.graphisoft.com/t5/Collaboration-with-other/IfcSpaces-unexpectedly-embed-other-objects/td-p/366746)
"""
from usecase import check, model
import ifcnext

with ifcnext.open(model("buildingsmart/Building-Architecture.ifc")) as m:
    rooms = {r["id"]: r["name"] for r in m.elements(types=["IfcSpace"], select=["id", "name"])}
    content = {name: [] for name in rooms.values()}
    for r in m.elements(select=["name", "type", "container"]):
        if r.get("container") in content:
            content[r["container"]].append(r["name"])
for room, things in content.items():
    print(f"{room}: {', '.join(things) or 'nothing'}")

check(content, {"living room": ["kitchen"], "entry hall": []})
