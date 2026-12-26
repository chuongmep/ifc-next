"""Find the rooms on both sides of a door

Need: The door schedule should say which rooms a door joins. The file has no relation for it.
From: [Reference spaces syntax in door schedules](https://community.osarch.org/discussion/comment/24415)
"""
from usecase import check, meshes, model
import ifcnext

with ifcnext.open(model("office.ifc")) as m:
    names = {r["id"]: r["name"] for r in m.elements(types=["IfcDoor", "IfcSpace"], select=["id", "name"])}
    doors = meshes(m, types=["IfcDoor"])
    rooms = meshes(m, types=["IfcSpace"], exclude=[])

reach = 0.3  # metres: more than half a wall
joined = {}
for i, door in doors.items():
    joined[names[i]] = sorted(
        names[j] for j, room in rooms.items()
        if all(door.low[k] - (reach if k < 2 else 0) < room.high[k] and door.high[k] + (reach if k < 2 else 0) > room.low[k] for k in range(3)))
    print(names[i], "joins", joined[names[i]])

check(joined, {"Front door": ["001"], "Door 001": ["001", "002"], "Door 101": ["101", "102"], "Door 201": ["201", "202"]})
