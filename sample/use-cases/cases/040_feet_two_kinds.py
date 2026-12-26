"""Tell US survey feet from international feet

Need: Far from the origin the two kinds of foot are metres apart, and the model lands beside the road.
From: [IFC imports in wrong location (US foot)](https://community.trimble.com/discussion/ifc-imports-in-wrong-location)
"""
from usecase import check, model
import ifcnext

def metres_per_foot(m):
    """IfcConversionBasedUnit > IfcMeasureWithUnit > value."""
    unit = next(m.entities("IfcConversionBasedUnit"))["args"]
    return unit[2], m.get_entity(int(unit[3][1:]))["args"][0]


east = {}
for kind in ["foot-international", "foot-us-survey"]:
    with ifcnext.open(model(f"questions/{kind}.ifc")) as m:
        name, factor = metres_per_foot(m)
        if isinstance(factor, dict):  # a value with its type: {"type": "IFCLENGTHMEASURE", "value": 0.3048}
            factor = factor["value"]
    east[kind] = 2_000_000 * factor
    print(f"{name:16} 1 foot = {factor:.9f} m, 2 000 000 feet = {east[kind]:.3f} m")
apart = east["foot-us-survey"] - east["foot-international"]
print(f"{apart:.2f} m apart")

check(apart, 2_000_000 * (1200 / 3937 - 0.3048), 1e-3)
