"""Read properties that are kept on the type

Need: The value is on the door type, so a viewer shows nothing on the door.
From: [Properties and values not shown in Solibri](https://society.solibri.com/topic/3128/properties-and-values-not-shown-in-solibri)
"""
from usecase import check, model
import ifcnext

with ifcnext.open(model("questions/property-on-type.ifc")) as m:
    air = next(m.elements(where=["Air.Flow?"], select=["Air.Flow", "Air.Maker"]))
    print(air)

check(air["Air.Flow"], 0.05)  # only on the type
check(air["Air.Maker"], "inst")  # on both: the element wins
