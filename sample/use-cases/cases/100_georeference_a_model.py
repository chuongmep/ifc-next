"""Give a model its place on the map

Need: The model was drawn at zero. The surveyor sends the coordinates of that point.
From: [Geolocation Management of IFC Files in Bonsai](https://community.osarch.org/discussion/2999)
Limit: Neither the writer nor the editor has an operation for the map conversion. The case adds the two lines as text.
"""
import re

from usecase import check, limit, model, output
import ifcnext

path = output("on-the-map.ifc")
with open(model("office.ifc"), encoding="utf-8") as f:
    text = f.read()
context = re.search(r"(#\d+)=IFCGEOMETRICREPRESENTATIONCONTEXT\(", text).group(1)
free = max(int(n) for n in re.findall(r"^#(\d+)=", text, re.M)) + 1
lines = (f"#{free}=IFCPROJECTEDCRS('EPSG:32760',$,'WGS84',$,$,$,$);\n"
         f"#{free + 1}=IFCMAPCONVERSION({context},#{free},729013.35,9063992.68,1.3,1.,0.,0.001);\n")
head, tail = text.rsplit("ENDSEC;", 1)
with open(path, "w", encoding="utf-8", newline="\n") as f:
    f.write(head + lines + "ENDSEC;" + tail)

with ifcnext.open(path) as m:
    position = next(m.entities("IfcMapConversion"))["args"][2:5]
    ok = m.validate("schema")["ok"]
print(position, "passes the schema check:", ok)
with ifcnext.Editor(model("office.ifc")) as editor:
    try:
        editor.call("map_conversion", eastings=729013.35, northings=9063992.68)
        works = True
    except ifcnext.Error as e:
        print("editor:", str(e)[:60])
        works = False
limit("no operation writes a map conversion", works)

check([position, ok], [[729013.35, 9063992.68, 1.3], True])
