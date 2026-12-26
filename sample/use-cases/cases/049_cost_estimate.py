"""Price a model with a price list

Need: The estimator has a price per type and wants the total from the model.
From: [Extracting data from IFC to estimation software](https://forums.buildingsmart.org/t/help-regarding-extracting-importing-data-from-ifc-to-estimation-software/3953)
"""
from usecase import check, model
import ifcnext

AREA = "Qto_WallBaseQuantities.NetSideArea"
price = {"Exterior 300": 240.0, "Interior 200": 95.0}  # per square metre
with ifcnext.open(model("office.ifc")) as m:
    rows = m.group(by="type_name", types=["IfcWall"], sum=[AREA])["rows"]
total = 0
for r in rows:
    name, area = r["keys"][0], r["sums"][0]
    cost = area * price.get(name, 0)
    total += cost
    print(f"{name:14} {area:8.2f} m2 x {price.get(name, 0):6.2f} = {cost:10.2f}")
print(f"{'total':42}{total:10.2f}")

outer, inner = 6 * 12.3 * 3 + 6 * 7.7 * 3 - 12 * 1.8 - 2.1, 3 * (7.7 * 3 - 0.9 * 2.1)
check(total, outer * 240 + inner * 95, 0.01)
