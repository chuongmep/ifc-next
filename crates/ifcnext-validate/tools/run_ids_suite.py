"""Run buildingSMART's IDS test cases through ifcnext validate.

    git clone --depth 1 https://github.com/buildingSMART/IDS
    cargo build --release -p ifcnext-cli
    python run_ids_suite.py target/release/ifcnext IDS/Documentation/ImplementersDocumentation/TestCases out.json

pass-*   : the model must pass the IDS (exit 0)
fail-*   : the model must fail it (exit 1)
invalid-*: the case is invalid; the model must not pass (exit 2, the IDS file is rejected, or 1)

Prints the score per facet and each case that did not give the expected result;
out.json has every case with its output.
"""
import json, subprocess, sys, time
from pathlib import Path

exe, root, out = str(Path(sys.argv[1]).resolve()), Path(sys.argv[2]), Path(sys.argv[3])
rows = []
t0 = time.time()
for ids in sorted(root.glob("*/*.ids")):
    kind = ids.name.split("-", 1)[0]
    ifc = ids.with_suffix(".ifc")
    want = {"pass": 0, "fail": 1, "invalid": 2}[kind]
    p = subprocess.run([exe, "validate", str(ifc), "--rules", str(ids), "--format", "json"],
                       capture_output=True, text=True, encoding="utf-8", errors="replace")
    got = p.returncode
    rows.append({"facet": ids.parent.name, "case": ids.stem, "want": want, "got": got,
                 "ok": got == want or (want == 2 and got == 1), "stderr": p.stderr.strip(), "stdout": p.stdout[:3000]})
dt = time.time() - t0
out.write_text(json.dumps(rows, indent=1), encoding="utf-8")
by = {}
for r in rows:
    b = by.setdefault(r["facet"], [0, 0])
    b[0] += r["ok"]; b[1] += 1
tot = sum(r["ok"] for r in rows)
for f, (a, n) in sorted(by.items()):
    print(f"{f:15} {a:4}/{n}")
print(f"{'total':15} {tot:4}/{len(rows)}  ({dt:.1f} s)")
for r in rows:
    if not r["ok"]:
        print(f"  X {r['facet']}/{r['case']}  want {r['want']} got {r['got']}  {r["stderr"][-260:]}")
