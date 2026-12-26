"""Read names with accents

Need: Hungarian, Vietnamese or German text comes out as question marks or strange signs.
From: [IFC character encoding control](https://community.graphisoft.com/t5/Collaboration-with-other/IFC-character-encoding-control/td-p/381223)
"""
from usecase import check, model
import ifcnext

with ifcnext.open(model("questions/accents-and-quotes.ifc")) as m:
    values = next(m.elements(where=["T.X2?"], select=["props"]))["props"]["T"]
    for name, value in values.items():
        print(f"{name:12} {value}")

# the same word, written in the three ways the STEP format allows
check([values["X2"], values["X"], values["S"]], ["Földszint"] * 3)
check(values["PB_S"], "szerkesztő")
check(values["Utf8"], "Tường gạch Földszint")
