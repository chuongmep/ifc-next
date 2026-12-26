"""Small helpers of the cases. Everything that answers a question is in the case itself.

    model("office.ifc")   a file of models/, or your own: python 013_x.py mine.ifc
    output("rooms.csv")   a path in out/
    check(got, want)      stops the case when the answer is not the expected one
    limit(text, works)    something ifcnext cannot do yet, and what it would look like if it could
    meshes(model)         the 3D shape of each element: volume, area, box, triangles
"""
import json
import math
import os
import struct
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.stdout.reconfigure(encoding="utf-8")
if "IFCNEXT_LIB" in os.environ:  # a build of this repository, with the Python code next to it
    sys.path.insert(0, os.path.join(ROOT, "..", "..", "bindings", "python"))

OWN_FILE = len(sys.argv) > 1
"""True when the case runs on your file: there is no expected answer then."""


def model(name):
    return sys.argv[1] if OWN_FILE else os.path.join(ROOT, "models", *name.split("/"))


def output(name):
    folder = os.path.join(ROOT, "out")
    os.makedirs(folder, exist_ok=True)
    return os.path.join(folder, name)


def same(got, want, tolerance):
    if isinstance(want, dict):
        return isinstance(got, dict) and got.keys() == want.keys() and all(same(got[k], want[k], tolerance) for k in want)
    if isinstance(want, (list, tuple)):
        return isinstance(got, (list, tuple)) and len(got) == len(want) and all(same(g, w, tolerance) for g, w in zip(got, want))
    if isinstance(want, float) and isinstance(got, (int, float)):
        return abs(got - want) <= tolerance
    return got == want


def check(got, want, tolerance=1e-4):
    if not OWN_FILE and not same(got, want, tolerance):
        sys.exit(f"WRONG: got {got!r}, expected {want!r}")


def limit(text, works):
    print("LIMIT:", text)
    if works and not OWN_FILE:
        sys.exit("FIXED: this limit is gone. Update the case.")


class Mesh:
    """The triangles of one element, in metres, Z up."""

    def __init__(self, points, triangles):
        self.points, self.triangles = points, triangles
        self.low = [min(p[k] for p in points) for k in range(3)]
        self.high = [max(p[k] for p in points) for k in range(3)]
        self.size = [h - l for l, h in zip(self.low, self.high)]
        self.volume = self.area = 0.0
        for t in triangles:
            a, b, c = ([points[i][k] - self.low[k] for k in range(3)] for i in t)
            n = cross([y - x for x, y in zip(a, b)], [y - x for x, y in zip(a, c)])
            self.area += math.hypot(*n) / 2
            self.volume += sum(x * y for x, y in zip(a, n)) / 6


def cross(u, v):
    return [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]


def meshes(m, **options):
    """`{id: Mesh}` of an open model, read from the GLB ifcnext makes in memory."""
    glb, _ = m.convert_bytes("glb", y_up=False, **options)
    size = struct.unpack_from("<I", glb, 12)[0]
    doc, data = json.loads(glb[20:20 + size]), glb[28 + size:]

    def read(index):
        accessor = doc["accessors"][index]
        view = doc["bufferViews"][accessor["bufferView"]]
        start = view.get("byteOffset", 0) + accessor.get("byteOffset", 0)
        width = 3 if accessor["type"] == "VEC3" else 1
        kind = {5126: "f", 5125: "I", 5123: "H"}[accessor["componentType"]]
        values = struct.unpack_from(f"<{accessor['count'] * width}{kind}", data, start)
        return [values[k:k + width] for k in range(0, len(values), width)] if width > 1 else values

    found = {}
    for node in doc.get("nodes", []):
        if "mesh" not in node:
            continue
        points, triangles = [], []
        for part in doc["meshes"][node["mesh"]]["primitives"]:
            first = len(points)
            points += read(part["attributes"]["POSITION"])
            flat = read(part["indices"])
            triangles += [[first + i for i in flat[k:k + 3]] for k in range(0, len(flat), 3)]
        found[node["extras"]["id"]] = Mesh(points, triangles)
    return found
