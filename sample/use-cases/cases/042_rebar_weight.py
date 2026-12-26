"""Weigh rebar groups, not single bars

Need: One entity stands for four bars, but its weight is the weight of one.
From: [Weight of rebar group](https://community.trimble.com/question/weight-of-rebar-group-tc)
"""
from usecase import check, model
import ifcnext

SET = "Qto_ReinforcingElementBaseQuantities"
with ifcnext.open(model("rebar.ifc")) as m:
    bars = list(m.elements(types=["IfcReinforcingBar"], select=["name", f"{SET}.Count", f"{SET}.Weight"]))
total = 0
for r in bars:
    kg = r[f"{SET}.Count"] * r[f"{SET}.Weight"]
    total += kg
    print(f"{r['name']:12} {r[f'{SET}.Count']} x {r[f'{SET}.Weight']} = {kg:.2f} kg")

steel = 7850 * 3.14159265 / 4  # kg/m3 times pi / 4
check(total, steel * 6 * (4 * 0.016**2 + 0.012**2), 0.01)
