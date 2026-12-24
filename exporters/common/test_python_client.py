"""Exercise ifcnext_writer.py against the real library, then validate the
result with the ifcnext CLI.

    py exporters/common/test_python_client.py [path/to/ifcnext.dll] [path/to/ifcnext.exe]

Defaults: target/debug of this repository.
"""

import gc
import json
import os
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, "..", ".."))
sys.path.insert(0, HERE)
from ifcnext_writer import IfcWriter, IfcnextError  # noqa: E402

lib = sys.argv[1] if len(sys.argv) > 1 else os.path.join(ROOT, "target", "debug", "ifcnext.dll" if os.name == "nt" else "libifcnext.so")
cli = sys.argv[2] if len(sys.argv) > 2 else os.path.join(ROOT, "target", "debug", "ifcnext.exe" if os.name == "nt" else "ifcnext")

CUBE_P = [0, 0, 0, 1, 0, 0, 1, 1, 0, 0, 1, 0, 0, 0, 1, 1, 0, 1, 1, 1, 1, 0, 1, 1]
CUBE_I = [0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 1, 2, 6, 1, 6, 5, 2, 3, 7, 2, 7, 6, 3, 0, 4, 3, 4, 7]

out = os.path.join(tempfile.mkdtemp(), "python_client.ifc")
with IfcWriter(out, schema="IFC4", units="m", project="Python client", lib=lib) as w:
    l0 = w.storey("Ground", 0.0)
    l1 = w.storey("First", 3.0)
    conc = w.material("Concrete", (0.6, 0.6, 0.6))
    wt = w.type("IfcWall", "Basic", material=conc, psets={"Pset_WallCommon": {"LoadBearing": True}})
    item = w.mesh(CUBE_P, CUBE_I, color=(0.8, 0.2, 0.2))
    item32 = w.mesh(CUBE_P, CUBE_I, float_type="f32")
    r = w.element("IfcWall", name="W1", storey=l0, items=[item], type=wt, material=conc, key="python:1",
                  placement={"origin": [2, 0, 0]}, psets={"Pset_WallCommon": {"IsExternal": True}})
    w.element("IfcColumn", name="C1", storey=l1, items=[item32], placement={"origin": [0, 0, 3]})
    x = w.extrusion({"type": "circle", "radius": 0.2}, 3.0)
    w.element("IfcColumn", name="C2", storey="Ground", items=[x])
    w.pset(r["id"], "Qto_WallBaseQuantities", quantities={"Length": 1.0})
    try:
        w.element("IfcWall", storey="Nope")
        raise SystemExit("expected an error")
    except IfcnextError as e:
        assert e.code == "bad_request", e
summary = w.summary
assert summary["elements"] == 3, summary
assert len(r["guid"]) == 22


def digest(path):
    with open(path, "rb") as f:
        return f.read()


# an export that fails leaves the file of the last good one as it was
before = digest(out)
try:
    with IfcWriter(out, units="m", lib=lib) as w:
        w.storey("Ground", 0.0)
        raise RuntimeError("the export failed")
except RuntimeError:
    pass
assert digest(out) == before, "a failed export replaced the file"
w = IfcWriter(out, units="m", lib=lib)
w.storey("Ground", 0.0)
del w
gc.collect()
assert digest(out) == before, "a dropped writer replaced the file"
w = IfcWriter(out, units="m", lib=lib)
w.abort()
assert digest(out) == before, "abort() replaced the file"
try:
    w.storey("Ground", 0.0)
    raise SystemExit("expected an error")
except IfcnextError as e:
    assert e.code == "closed", e
assert os.listdir(os.path.dirname(out)) == [os.path.basename(out)], "temporary files left"

v = subprocess.run([cli, "validate", out], capture_output=True, text=True)
assert v.returncode == 0 and "0 problem(s)" in v.stdout, v.stdout + v.stderr
e = subprocess.run([cli, "-f", "ndjson", "elements", out, "-t", "IfcWall,IfcColumn", "-s", "name,storey,material,Pset_WallCommon.LoadBearing"],
                   capture_output=True, text=True)
recs = {json.loads(line)["name"]: json.loads(line) for line in e.stdout.splitlines()}
assert recs["W1"]["storey"] == "Ground" and recs["W1"]["material"] == "Concrete", recs
assert recs["W1"]["Pset_WallCommon.LoadBearing"] is True, recs
assert recs["C1"]["storey"] == "First", recs
c = subprocess.run([cli, "convert", out, out.replace(".ifc", ".glb")], capture_output=True, text=True)
assert "3 products" in c.stderr and "0 failed" in c.stderr, c.stderr
print("python client OK:", out, summary["entities"], "entities")
