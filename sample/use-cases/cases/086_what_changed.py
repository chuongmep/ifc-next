"""Compare two issues of a model

Need: A new version arrived. What is new, what is gone, and which properties are different?
From: [Is there any command line tool to diff two IFC models?](https://forums.buildingsmart.org/t/is-there-any-command-line-tool-to-diff-two-ifc-models/1252)
"""
from usecase import check, model
import ifcnext

def read(path):
    with ifcnext.open(path) as m:
        return {r["guid"]: r for r in m.elements(select=["guid", "name", "props"])}


old, new = read(model("office.ifc")), read(model("office-v2.ifc"))
added = [new[g]["name"] for g in new.keys() - old.keys()]
deleted = [old[g]["name"] for g in old.keys() - new.keys()]
changed = []
for g in old.keys() & new.keys():
    before, after = old[g].get("props") or {}, new[g].get("props") or {}
    for name in before.keys() | after.keys():
        a, b = before.get(name) or {}, after.get(name) or {}
        changed += [(old[g]["name"], f"{name}.{k}", a.get(k), b.get(k)) for k in a.keys() | b.keys() if a.get(k) != b.get(k)]
print("added:  ", added)
print("deleted:", deleted)
print("changed:", changed)

check([added, deleted], [["Column 1b"], ["Window 1a"]])
check(changed, [("Wall I 1", "Pset_WallCommon.FireRating", "EI60", "EI90")])
