"""Damaged files: small public files with random damage go through open, query, properties, checks and meshing.

    python fuzz.py COUNT FOLDER [FOLDER ...]
"""
import json
import os
import random
import re
import subprocess
import sys
import time
from pathlib import Path

from common import ENV, ROOT, save, say

HERE = Path(__file__)


def damage(b, r):
    b = bytearray(b)
    kind = r.choice(["bytes", "cut", "drop", "repeat", "number", "reference", "keyword"])
    n = r.choice([1, 1, 2, 5, 20])
    for _ in range(n):
        if len(b) < 50:
            break
        i = r.randrange(len(b))
        if kind == "bytes":
            b[i] = r.randrange(256)
        elif kind == "cut":
            del b[max(i, 20):]
        elif kind == "drop":
            del b[i:i + r.randrange(1, 200)]
        elif kind == "repeat":
            b[i:i] = b[i:i + r.randrange(1, 400)]
        else:
            pat = {"number": rb"-?\d+\.\d*(?:E-?\d+)?", "reference": rb"#\d+", "keyword": rb"IFC[A-Z0-9]+"}[kind]
            m = re.compile(pat).search(b, i)
            if m:
                new = {"number": lambda: r.choice([b"0.", b"-1.", b"1.E308", b"1.E-300", b"-1.E18", b"$", b"1.E9999", b"0.0000001"]),
                       "reference": lambda: b"#%d" % r.choice([0, 1, r.randrange(1, 5000), 2**40, 2**64 - 1]),
                       "keyword": lambda: r.choice([b"IFCWALL", b"IFCPOLYLINE", b"IFCBOOLEANRESULT", b"IFCMAPPEDITEM", b"IFCX", b"IFCCIRCLE"])}[kind]()
                b[m.start():m.end()] = new
    return kind, bytes(b)


if sys.argv[1] == "--worker":
    sys.path.insert(0, str(ROOT / "bindings" / "python"))
    import ifcnext

    a, z, seeds = int(sys.argv[2]), int(sys.argv[3]), json.loads(Path(sys.argv[4]).read_text())
    path = f"/tmp/fuzz-{a}.ifc"
    for k in range(a, z):
        r = random.Random(k)
        kind, b = damage(Path(r.choice(seeds)).read_bytes(), r)
        Path(path).write_bytes(b)
        print("start", k, kind, flush=True)
        t = time.time()
        res = []
        for what in ("open", "props", "mesh", "validate", "schema"):
            try:
                with ifcnext.open(path) as m:
                    if what == "props":
                        sum(1 for _ in m.elements(select=["props"]))
                    elif what == "mesh":
                        m.convert_bytes("glb")
                    elif what == "validate":
                        m.validate("IfcWall: exists([Name])")
                    elif what == "schema":
                        m.validate("schema")
                res.append("ok")
            except ifcnext.Error as e:
                res.append("panic" if "panic" in str(getattr(e, "code", "")) or "panic" in str(e).lower() else "error")
                if res[-1] == "panic":
                    print("PANIC", k, what, str(e)[:200], flush=True)
        print("done", k, kind, *res, round(time.time() - t, 3), flush=True)
    os.remove(path)
    sys.exit()

n = int(sys.argv[1])
seeds = {}  # one path for each distinct content
for d in sys.argv[2:]:
    for f in sorted(Path(d).rglob("*")):
        if f.suffix.lower() == ".ifc" and f.is_file() and 500 < f.stat().st_size < 400_000:
            seeds.setdefault(f.read_bytes(), str(f))
seeds = sorted(seeds.values())
Path("/tmp/fuzz-seeds.json").write_text(json.dumps(seeds))
say(len(seeds), "seed files")
ps = []
for w in range(4):
    a, z = n * w // 4, n * (w + 1) // 4
    ps.append((a, z, subprocess.Popen([sys.executable, str(HERE), "--worker", str(a), str(z), "/tmp/fuzz-seeds.json"], stdout=open(f"/tmp/fuzz-{w}.log", "w"), stderr=subprocess.STDOUT, env={**ENV, "RAYON_NUM_THREADS": "1", "IFCNEXT_INDEX": "off"})))
tally, crashes, slow = {}, 0, 0.0
for w, (a, z, p) in enumerate(ps):
    rc = p.wait()
    lines = [x.split() for x in open(f"/tmp/fuzz-{w}.log")]
    done = [x for x in lines if x and x[0] == "done"]
    crashes += rc != 0
    if rc:
        say("worker", w, "stopped with", rc, "after", lines[-3:])
    for x in done:
        for what, res in zip(("open", "props", "mesh", "validate", "schema"), x[3:8]):
            tally.setdefault(what, {}).setdefault(res, 0)
            tally[what][res] += 1
        tally.setdefault("kind", {}).setdefault(x[2], 0)
        tally["kind"][x[2]] += 1
        slow = max(slow, float(x[8]))
save("fuzz.json", {"files": sum(tally["kind"].values()), "seeds": len(seeds), "crashed_workers": crashes, "slowest_s": slow, "results": tally})
say(json.dumps(tally), "crashes", crashes, "slowest", slow)
