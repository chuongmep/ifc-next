"""Check the fire rating of a door against its wall

Need: A door in an EI60 wall may not be weaker than EI30. The two values are on two elements.
From: [Door fire rating](https://community.graphisoft.com/t5/Collaboration-with-other/Door-fire-rating/td-p/221840)
"""
from usecase import check, model
import ifcnext

RULE = {
    "id": "FIRE-1", "name": "A door in a rated wall has a rating", "types": "IfcDoor",
    "if": "exists([Host].[Pset_WallCommon.FireRating])", "check": "exists([Pset_DoorCommon.FireRating])",
    "message": "{[Name]} in {[Host].[Name]} ({[Host].[Pset_WallCommon.FireRating]}) has no rating",
}
with ifcnext.open(model("office.ifc")) as m:
    rule = m.validate([RULE])["rules"][0]
messages = [f["message"] for f in rule["failures"]]
print(*messages, sep="\n")

check(messages, ["Door 201 in Wall I 2 (EI60) has no rating"])
