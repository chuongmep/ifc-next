"""Read and filter values with an apostrophe

Need: A room called Client's office breaks the viewer, and nothing after it is read.
From: [How do we properly handle apostrophes in IfcLabel?](https://forums.buildingsmart.org/t/how-do-we-properly-handle-apostrophes-in-ifclabel/4231)
"""
from usecase import check, model
import ifcnext

with ifcnext.open(model("questions/accents-and-quotes.ifc")) as m:
    hits = list(m.elements(where=["T.Apo=Client's office"], select=["name", "T.Apo"]))
    print(hits)

check([h["T.Apo"] for h in hits], ["Client's office"])
