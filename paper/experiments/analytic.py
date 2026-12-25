"""Solids whose volume is known exactly, meshed by both libraries with their default settings."""
import json
import math
import os
import subprocess
import sys
from pathlib import Path

from common import ENV, save, say

HEAD = """ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('ViewDefinition [ReferenceView]'),'2;1');
FILE_NAME('a.ifc','2026-01-01T00:00:00',(''),(''),'','','');
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#1=IFCPROJECT('0000000000000000000001',$,'P',$,$,$,$,(#20),#10);
#10=IFCUNITASSIGNMENT((#11,#12));
#11=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);
#12=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);
#20=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-05,#21,$);
#21=IFCAXIS2PLACEMENT3D(#22,$,$);
#22=IFCCARTESIANPOINT((0.,0.,0.));
#23=IFCDIRECTION((0.,0.,1.));
#25=IFCGEOMETRICREPRESENTATIONSUBCONTEXT('Body','Model',*,*,*,*,#20,$,.MODEL_VIEW.,$);
#30=IFCLOCALPLACEMENT($,#21);
"""
TAIL = "#90=IFCSHAPEREPRESENTATION(#25,'Body','{kind}',(#80));\n#91=IFCPRODUCTDEFINITIONSHAPE($,$,(#90));\n#92=IFCWALL('0000000000000000000092',$,'W',$,$,#30,#91,$,$);\n{more}ENDSEC;\nEND-ISO-10303-21;\n"
P2 = "#40=IFCCARTESIANPOINT((0.,0.));\n#41=IFCAXIS2PLACEMENT2D(#40,$);\n"
pi = math.pi


def ext(profile, h):
    return P2 + f"#50={profile};\n#80=IFCEXTRUDEDAREASOLID(#50,#21,#23,{h:.6f});\n"


def opening(k, x, z, solid):
    """An opening whose local z runs through the wall (along +y)."""
    return (f"#{k}=IFCCARTESIANPOINT(({x},-0.5,{z}));\n#{k + 1}=IFCDIRECTION((0.,1.,0.));\n#{k + 2}=IFCDIRECTION((1.,0.,0.));\n#{k + 3}=IFCAXIS2PLACEMENT3D(#{k},#{k + 1},#{k + 2});\n"
            f"#{k + 4}=IFCLOCALPLACEMENT(#30,#{k + 3});\n#{k + 5}={solid};\n#{k + 6}=IFCEXTRUDEDAREASOLID(#{k + 5},#21,#23,1.);\n#{k + 7}=IFCSHAPEREPRESENTATION(#25,'Body','SweptSolid',(#{k + 6}));\n"
            f"#{k + 8}=IFCPRODUCTDEFINITIONSHAPE($,$,(#{k + 7}));\n#{k + 9}=IFCOPENINGELEMENT('00000000000000000{k + 9:05}',$,$,$,$,#{k + 4},#{k + 8},$,.OPENING.);\n"
            f"#{k + 10}=IFCRELVOIDSELEMENT('00000000000000000{k + 10:05}',$,$,$,#92,#{k + 9});\n")


WALL = ext("IFCRECTANGLEPROFILEDEF(.AREA.,$,#41,4.,0.2)", 3)
rect = lambda w, h: f"IFCRECTANGLEPROFILEDEF(.AREA.,$,#41,{w},{h})"
CASES = [
    ("Box extrusion", "SweptSolid", WALL, "", 2.4, 0),
    ("Wall, two rectangular openings", "SweptSolid", WALL, opening(100, -1.0, 1.05, rect(0.9, 2.1)) + opening(200, 1.0, 1.5, rect(0.9, 1.2)), 2.4 - 0.2 * 0.9 * 3.3, 0),
    ("Wall, round opening", "SweptSolid", WALL, opening(100, 0.0, 1.5, "IFCCIRCLEPROFILEDEF(.AREA.,$,#41,0.5)"), 2.4 - 0.2 * pi * 0.25, 1),
    ("Wall clipped by a sloping half space", "Clipping", P2 + "#50=IFCRECTANGLEPROFILEDEF(.AREA.,$,#41,4.,0.2);\n#51=IFCEXTRUDEDAREASOLID(#50,#21,#23,3.);\n#52=IFCCARTESIANPOINT((0.,0.,2.5));\n"
     "#53=IFCDIRECTION((-0.2,0.,1.));\n#54=IFCAXIS2PLACEMENT3D(#52,#53,$);\n#55=IFCPLANE(#54);\n#56=IFCHALFSPACESOLID(#55,.F.);\n#80=IFCBOOLEANCLIPPINGRESULT(.DIFFERENCE.,#51,#56);\n", "", 4 * 0.2 * 2.5, 0),
    ("I section, sharp corners", "SweptSolid", ext("IFCISHAPEPROFILEDEF(.AREA.,$,#41,0.2,0.3,0.01,0.02,$,$,$)", 6), "", 6 * (2 * 0.2 * 0.02 + 0.26 * 0.01), 0),
    ("I section, filleted", "SweptSolid", ext("IFCISHAPEPROFILEDEF(.AREA.,$,#41,0.2,0.3,0.01,0.02,0.015,$,$)", 6), "", 6 * (2 * 0.2 * 0.02 + 0.26 * 0.01 + (4 - pi) * 0.015**2), 1),
    ("Rectangular hollow section", "SweptSolid", ext("IFCRECTANGLEHOLLOWPROFILEDEF(.AREA.,$,#41,0.2,0.1,0.008,$,$)", 6), "", 6 * (0.2 * 0.1 - 0.184 * 0.084), 0),
    ("Circular column", "SweptSolid", ext("IFCCIRCLEPROFILEDEF(.AREA.,$,#41,0.25)", 3), "", 3 * pi * 0.0625, 1),
    ("Circular hollow section", "SweptSolid", ext("IFCCIRCLEHOLLOWPROFILEDEF(.AREA.,$,#41,0.1,0.01)", 6), "", 6 * pi * (0.01 - 0.0081), 1),
    ("Elliptical column", "SweptSolid", ext("IFCELLIPSEPROFILEDEF(.AREA.,$,#41,0.4,0.2)", 3), "", 3 * pi * 0.08, 1),
    ("Tapered extrusion", "AdvancedSweptSolid", P2 + "#50=IFCRECTANGLEPROFILEDEF(.AREA.,$,#41,0.6,0.4);\n#51=IFCRECTANGLEPROFILEDEF(.AREA.,$,#41,0.3,0.2);\n#80=IFCEXTRUDEDAREASOLIDTAPERED(#50,#21,#23,3.,#51);\n", "", (0.24 + 0.06 + math.sqrt(0.24 * 0.06)), 0),
    ("Quarter revolution", "SweptSolid", "#42=IFCCARTESIANPOINT((2.,0.));\n#41=IFCAXIS2PLACEMENT2D(#42,$);\n#50=IFCRECTANGLEPROFILEDEF(.AREA.,$,#41,0.2,0.3);\n#51=IFCDIRECTION((0.,1.,0.));\n#52=IFCAXIS1PLACEMENT(#22,#51);\n"
     "#80=IFCREVOLVEDAREASOLID(#50,#21,#52,1.5707963267948966);\n", "", 0.06 * 2 * pi / 2, 1),
    ("Swept disk, bent bar", "AdvancedSweptSolid", "#60=IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(1.,0.,0.),(1.0707106781186547,0.029289321881345254,0.),(1.1,0.1,0.),(1.1,1.1,0.)));\n"
     "#61=IFCINDEXEDPOLYCURVE(#60,(IFCLINEINDEX((1,2)),IFCARCINDEX((2,3,4)),IFCLINEINDEX((4,5))),$);\n#80=IFCSWEPTDISKSOLID(#61,0.02,$,$,$);\n", "", pi * 0.0004 * (2 + 0.1 * pi / 2), 1),
    ("Block minus sphere", "CSG", "#61=IFCBLOCK(#62,2.,2.,2.);\n#62=IFCAXIS2PLACEMENT3D(#63,$,$);\n#63=IFCCARTESIANPOINT((-1.,-1.,-1.));\n#64=IFCSPHERE(#21,0.8);\n#80=IFCBOOLEANRESULT(.DIFFERENCE.,#61,#64);\n", "", 8 - 4 / 3 * pi * 0.512, 1),
]
W = Path("/tmp/bench-analytic")
W.mkdir(exist_ok=True)
rows = []
for i, (name, kind, body, more, exact, curved) in enumerate(CASES):
    f = W / f"{i:02}.ifc"
    f.write_text(HEAD + body + TAIL.format(kind=kind, more=more))
    row = {"case": name, "exact_m3": exact, "curved": bool(curved)}
    for lib in ("ifcnext", "ifcopenshell"):
        o = W / f"{i:02}-{lib}.json"
        r = subprocess.run([sys.executable, str(Path(__file__).with_name("meshstat.py")), lib, str(f), str(o)], capture_output=True, text=True, env=ENV)
        d = json.loads(o.read_text()).get("products", {}) if r.returncode == 0 else {}
        s = next(iter(d.values()), None)
        row[lib] = s and {"volume": s["v"], "error": s["v"] / exact - 1, "triangles": s["n"], "closed": s["closed"]}
    rows.append(row)
    say(f"{name:40} {exact:9.5f} " + " ".join(f"{lib}: {row[lib]['error'] * 100:+9.5f} % {row[lib]['triangles']:5} {row[lib]['closed']}" if row[lib] else f"{lib}: none" for lib in ("ifcnext", "ifcopenshell")))
save("analytic.json", rows)
