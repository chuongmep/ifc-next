"""Keep large numbers exact

Need: A viewer shows 29326500000 as another number, because it keeps 32 bits.
From: [IfcInteger values outside the signed 32-bit range are truncated](https://github.com/ThatOpen/engine_web-ifc/issues/2148)
"""
from usecase import check, model
import ifcnext

with ifcnext.open(model("questions/flow-without-unit.ifc")) as m:
    value = next(m.elements(where=["A.Vol?"], select=["A.Vol"]))["A.Vol"]
    print(f"{value:.0f}")

check(value, 29326500000)
