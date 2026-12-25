"""Volume, area, bounds, closedness and triangle count of every product of a file, by either library.

    python meshstat.py ifcnext|ifcopenshell FILE OUT.json
"""
import json
import os
import subprocess
import sys
import tempfile

import numpy as np

LIB, FILE, OUT = sys.argv[1:4]
CLI = os.environ.get("IFCNEXT_CLI", "ifcnext")


def stats(p, t):
    if len(t) == 0:
        return None
    p = np.asarray(p, float)
    lo, hi = p[t.ravel()].min(0), p[t.ravel()].max(0)
    q = p - (lo + hi) / 2
    a, b, c = q[t[:, 0]], q[t[:, 1]], q[t[:, 2]]
    n = np.cross(b - a, c - a)
    # closed: every edge is used as often in one direction as in the other, once points are welded
    key = np.round(q / max(1e-5, 1e-6 * np.linalg.norm(hi - lo))).astype(np.int64)
    ids = np.unique(key, axis=0, return_inverse=True)[1].reshape(-1)[t]
    e = np.concatenate([ids[:, [0, 1]], ids[:, [1, 2]], ids[:, [2, 0]]])
    e = e[e[:, 0] != e[:, 1]]
    s = np.where(e[:, 0] < e[:, 1], 1, -1)
    u, inv = np.unique(np.sort(e, axis=1), axis=0, return_inverse=True)
    closed = not np.any(np.bincount(inv.reshape(-1), weights=s))
    return {"v": float(np.einsum("ij,ij->i", a, n).sum() / 6), "a": float(np.linalg.norm(n, axis=1).sum() / 2),
            "lo": lo.tolist(), "hi": hi.tolist(), "closed": bool(closed), "n": len(t)}


def ifcnext():
    """Single precision steps by more than 1 mm beyond 10 km from the origin: such files are exported again with --center."""
    d = export()
    p = d.get("products", {})
    if p and max(abs(x) for s in p.values() for x in s["lo"] + s["hi"]) > 1e4:
        d = {**export("--center"), "centered": True, "volumes_without_center": {k: s["v"] for k, s in p.items()}}
    return d


def export(*options):
    out = {}
    with tempfile.TemporaryDirectory() as d:
        r = subprocess.run([CLI, "-f", "json", "convert", FILE, f"{d}/o.gltf", "--z-up", "--no-index", *options], capture_output=True, text=True)
        if r.returncode:
            return {"error": r.stderr[-300:]}
        g = json.load(open(f"{d}/o.gltf"))
        bufs = [np.fromfile(os.path.join(d, b["uri"]), np.uint8) for b in g.get("buffers", [])]

        def acc_idx(i):
            a = g["accessors"][i]
            v = g["bufferViews"][a["bufferView"]]
            ty = {5125: "<u4", 5123: "<u2"}[a["componentType"]]
            at = v.get("byteOffset", 0) + a.get("byteOffset", 0)
            return bufs[v["buffer"]][at:at + a["count"] * int(ty[2])].view(ty).astype(np.int64).reshape(-1, 3)

        def acc_pos(i):
            a = g["accessors"][i]
            v = g["bufferViews"][a["bufferView"]]
            at = v.get("byteOffset", 0) + a.get("byteOffset", 0)
            return bufs[v["buffer"]][at:at + a["count"] * 12].view("<f4").reshape(-1, 3)

        for node in g.get("nodes", []):
            if "mesh" not in node or "id" not in node.get("extras", {}):
                continue
            ps, ts, k = [], [], 0
            for pr in g["meshes"][node["mesh"]]["primitives"]:
                p, t = acc_pos(pr["attributes"]["POSITION"]), acc_idx(pr["indices"])
                ps.append(p), ts.append(t + k)
                k += len(p)
            s = stats(np.concatenate(ps), np.concatenate(ts))
            if s:
                out[node["extras"]["id"]] = {**s, "type": node["extras"]["type"].upper()}
        rep = json.loads(r.stdout).get("geometry", {})
    return {"products": out, "failed": rep.get("failed"), "warnings": rep.get("warnings")}


def ifcopenshell():
    import ifcopenshell
    import ifcopenshell.geom as G

    try:
        f = ifcopenshell.open(FILE)
    except Exception as e:  # noqa: BLE001
        return {"error": str(e)[:300]}
    s = G.settings()
    s.set("use-world-coords", True)
    out = {}
    skip = f.by_type("IfcSpace") + f.by_type("IfcOpeningElement")
    it = G.iterator(s, f, 1, exclude=skip) if skip else G.iterator(s, f, 1)
    if it.initialize():
        while True:
            sh = it.get()
            t = np.array(sh.geometry.faces, np.int64).reshape(-1, 3)
            st = stats(np.array(sh.geometry.verts).reshape(-1, 3), t)
            if st:
                out[sh.id] = {**st, "type": f.by_id(sh.id).is_a().upper()}
            if not it.next():
                break
    return {"products": out}


json.dump(ifcnext() if LIB == "ifcnext" else ifcopenshell(), open(OUT, "w"))
