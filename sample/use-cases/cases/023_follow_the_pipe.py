"""Follow a pipe run from port to port

Need: Starting at the pump, which pipes come next? You need it to find what a closed valve shuts off.
From: [I need a IfcDistributionSystem and Circuit doctor](https://community.osarch.org/discussion/comment/24061)
"""
from usecase import check, model
import ifcnext

def number(ref):
    return int(ref[1:])


with ifcnext.open(model("mep.ifc")) as m:
    names = {r["id"]: r["name"] for r in m.elements(select=["id", "name"])}
    owner = {number(port): number(r["args"][4]) for r in m.entities("IfcRelNests") for port in r["args"][5]}
    after = {owner[number(r["args"][4])]: owner[number(r["args"][5])] for r in m.entities("IfcRelConnectsPorts")}

here = next(i for i, name in names.items() if name == "Pump")
run = [names[here]]
while here in after:
    here = after[here]
    run.append(names[here])
print(" > ".join(run))

check(run, ["Pump", "Branch A", "Branch B"])
