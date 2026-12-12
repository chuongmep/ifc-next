"""Build one C# file that runs the Revit exporter inside Revit with the
OpsRecorder (no native code loaded into Revit), for Revit C# scripting tools
such as an MCP `execute_csharp` (class style, entry `Main(Document doc,
string outDir)`, transaction "rollback").

    py verify_in_revit.py revit_verify.cs
    # run revit_verify.cs inside Revit with args {"outDir": "C:/temp"}, then:
    py ../common/replay_ops.py C:/temp/revit_ops.ndjson C:/temp/revit.ifc
    ifcnext validate C:/temp/revit.ifc
"""
import os
import sys

here = os.path.dirname(os.path.abspath(__file__))
files = [os.path.join(here, "..", "common", "IfcNext.cs"), os.path.join(here, "RevitIfcExport.cs")]
usings, body = {"using System.IO;", "using System.Linq;", "using System.Collections.Generic;"}, []
for f in files:
    for line in open(f, encoding="utf-8").read().splitlines():
        (usings.add if line.startswith("using ") and line.endswith(";") else body.append)(line)
entry = open(os.path.join(here, "VerifyEntry.cs.txt"), encoding="utf-8").read()
with open(sys.argv[1] if len(sys.argv) > 1 else "revit_verify.cs", "w", encoding="utf-8") as out:
    out.write("\n".join(sorted(usings)) + "\n" + "\n".join(body) + "\n" + entry)
