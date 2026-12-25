"""Cost of each step by file size. python scale.py CELLS REPEATS NAME  (makes the file, measures, deletes it)"""
import json
import os
import subprocess
import sys

from common import CLI, MODELS, ROOT, clear_cache, cli, say, save, settle, summary

cells, reps, name = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
f = str(MODELS / f"{name}.ifc")
if not os.path.exists(f):
    subprocess.run([ROOT / "target/release/examples/gen", f, str(cells)], check=True)
W = ["-t", "IfcWall"]
FILTER = ["-f", "ndjson", "elements", f, *W, "-w", "name=Wall 12345*", "-s", "id,name,storey", "--limit", "5"]
runs = {}


def step(key, *args):
    r = cli(*args)
    if r["rc"] != 0:
        raise SystemExit(f"{key}: {r['rc']} {r['err']}")
    settle()
    runs.setdefault(key, []).append(r)
    say(f"{name} {key:18} {r['s']:9.4f} s {r['mb']:8.1f} MB")
    return r


with open(f, "rb") as h:  # warm the page cache as far as memory allows
    while h.read(1 << 26):
        pass
for i in range(reps):
    clear_cache()
    step("scan", "-f", "json", "info", f, "--top", "3", "--no-index")
    step("validate_scan", "-f", "json", "validate", f, "--max", "5")
    clear_cache()
    info = step("first_open", "-f", "json", "info", f, "--top", "3")
    step("reopen", "-f", "json", "info", f, "--top", "3")
    step("by_id", "query", f, "#500001")
    step("first_filter", *FILTER)
    step("filter", *FILTER)
    step("count", "-f", "json", "elements", f, *W, "--count")
    step("group", "-f", "json", "elements", f, "-g", "type")
    step("validate_index", "-f", "json", "validate", f, "--max", "5")
cache = {}
for d, _, fs in os.walk(os.environ.get("BENCH_CACHE", "/tmp/ifcnext-bench-cache")):
    for x in fs:
        ext = x.rsplit(".", 1)[-1]
        cache[ext] = cache.get(ext, 0) + os.path.getsize(os.path.join(d, x))
info = json.loads(info["out"])
save(f"scale_{name}.json", {"bytes": os.path.getsize(f), "entities": info["entities"], "cells": cells, "index_bytes": info["index"]["bytes"],
                            "cache_files": cache, "version": cli("--version")["out"].strip(), "steps": {k: summary(v) for k, v in runs.items()}})
clear_cache()
if "--keep" not in sys.argv:
    os.remove(f)
