"""Follow the references of one entity

Need: The value you need is not a property. It sits two references away in the raw file.
From: [Which element does the IFC opening id need to be written to?](https://community.safe.com/transformers-9/which-element-does-the-ifc-opening-id-need-to-be-written-to-23095)
"""
from usecase import check, model
import ifcnext

def entity(m, ref):
    return m.get_entity(int(ref.lstrip("#")))


with ifcnext.open(model("office.ifc")) as m:
    fills = next(m.entities("IfcRelFillsElement"))
    opening, filling = (entity(m, ref) for ref in fills["args"][4:6])
    print("opening:", opening["type"], opening["args"][2])
    print("filled by:", filling["type"], filling["args"][2])

check(opening["type"], "IFCOPENINGELEMENT")
check(opening["args"][2], filling["args"][2] + " opening")
