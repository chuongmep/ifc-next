"""Find the wall that holds each door

Need: A door schedule needs the wall of each door, and IFC joins them through an opening.
From: [Relationships in IFC](https://community.osarch.org/discussion/comment/8824)
"""
from usecase import check, model
import ifcnext

with ifcnext.open(model("office.ifc")) as m:
    walls = {v["name"]: v["value"] for v in m.evaluate("[Host].[Name]", types=["IfcDoor"])}
    for door, wall in walls.items():
        print(f"{door:12} is in {wall}")

check(walls, {"Front door": "Wall S 0", "Door 001": "Wall I 0", "Door 101": "Wall I 1", "Door 201": "Wall I 2"})
