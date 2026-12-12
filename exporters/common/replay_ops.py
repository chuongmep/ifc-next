"""Replay an operation recording (OpsRecorder in IfcNext.cs: ops.ndjson +
ops.bin) through the real writer.

    py exporters/common/replay_ops.py ops.ndjson out.ifc [ifcnext.dll]

Placeholder ids in the recording (>= 1e12) are replaced by the ids the real
writer returns, wherever they appear (storey, type, material, items,
element, ...). The `path` of the recorded writer.new is replaced by out.ifc.
"""

import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from ifcnext_writer import IfcWriter  # noqa: E402

FAKE = 1_000_000_000_000


def replay(ops_path, out_path, lib=None):
    ids = {}

    def fix(v):
        if isinstance(v, int) and not isinstance(v, bool) and v >= FAKE:
            if v not in ids:
                raise ValueError(f"placeholder id {v} used before it was created")
            return ids[v]
        if isinstance(v, list):
            return [fix(x) for x in v]
        if isinstance(v, dict):
            return {k: fix(x) for k, x in v.items()}
        return v

    with open(ops_path, encoding="utf-8") as f:
        lines = [json.loads(line) for line in f if line.strip()]
    binfile = os.path.splitext(ops_path)[0] + ".bin"
    blob = open(binfile, "rb").read() if os.path.exists(binfile) else b""
    new = lines[0]
    assert new.pop("op") == "writer.new", "the recording must start with writer.new"
    new.pop("path", None)
    w = IfcWriter(out_path, lib=lib, **new)
    fake = FAKE
    for req in lines[1:]:
        op = req.pop("op")
        data = b""
        if "bin" in req:
            off, n = req.pop("bin")
            data = blob[off:off + n]
        reply = w.call(op, data, **fix(req))
        real = reply.get("item", reply.get("id")) if isinstance(reply, dict) else None
        if op != "finish":
            if real is not None:
                ids[fake] = real
            fake += 1
    w.close()
    return w.summary


if __name__ == "__main__":
    s = replay(sys.argv[1], sys.argv[2], sys.argv[3] if len(sys.argv) > 3 else None)
    print(json.dumps(s))
