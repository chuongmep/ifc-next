"""The geometry task with each kernel IfcOpenShell offers: python kernels.py MODEL.ifc [...]"""
import json
import os
import sys

from common import run, save, say

if sys.argv[1] == "--worker":
    import multiprocessing
    import time

    import ifcopenshell
    import ifcopenshell.geom as G

    path, kernel = sys.argv[2:4]
    t = time.perf_counter()
    f = ifcopenshell.open(path)
    s = G.settings()
    s.set("use-world-coords", True)
    it = G.iterator(s, f, multiprocessing.cpu_count(), exclude=f.by_type("IfcSpace") + f.by_type("IfcOpeningElement"), geometry_library=kernel)
    n = tri = 0
    if it.initialize():
        while True:
            n, tri = n + 1, tri + len(it.get().geometry.faces) // 3
            if not it.next():
                break
    print(json.dumps({"seconds": time.perf_counter() - t, "products": n, "triangles": tri}))
    sys.exit()

rows = []
for path in sys.argv[1:]:
    for kernel in ("opencascade", "cgal", "cgal-simple", "hybrid-cgal-simple-opencascade"):
        r = run([sys.executable, __file__, "--worker", path, kernel], timeout=900)
        d = json.loads(r["out"].strip().splitlines()[-1]) if r["rc"] == 0 else {"error": f"{r['rc']} {r['err'][-200:]}"}
        rows.append({"model": os.path.basename(path), "kernel": kernel, "mb": r["mb"], **d})
        save("kernels.json", rows)
        say(rows[-1])
