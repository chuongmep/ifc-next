"""Shared helpers of the experiments: run a process, sample its private memory, keep the cache apart."""
import glob
import json
import os
import shutil
import statistics
import subprocess
import sys
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DATA = ROOT / "paper" / "data"
CLI = os.environ.get("IFCNEXT_CLI", str(ROOT / "target" / "release" / "ifcnext"))
LIB = os.environ.get("IFCNEXT_LIB", str(ROOT / "target" / "release" / "libifcnext.so"))
MODELS = Path(os.environ.get("IFC_MODELS", ROOT / "models"))
CACHE = os.environ.get("BENCH_CACHE", "/tmp/ifcnext-bench-cache")
ENV = {**os.environ, "IFCNEXT_CLI": CLI, "IFCNEXT_LIB": LIB, "IFCNEXT_CACHE_DIR": CACHE, "IFCNEXT_CACHE_MAX_MB": "30000"}


def clear_cache():
    """Forget every saved index and query table (our own cache folder only)."""
    shutil.rmtree(CACHE, ignore_errors=True)
    os.makedirs(CACHE)


def settle():
    """Wait for the background process that makes the query table."""
    while subprocess.run(["pgrep", "-f", "ifcnext make-table"], capture_output=True).stdout:
        time.sleep(0.05)


def _tree(pid):
    out = [pid]
    for f in glob.glob(f"/proc/{pid}/task/*/children"):
        try:
            for c in open(f).read().split():
                out += _tree(int(c))
        except OSError:
            pass
    return out


def _anon_kb(pid):
    n = 0
    for p in _tree(pid):
        try:
            for line in open(f"/proc/{p}/status"):
                if line.startswith("RssAnon"):
                    n += int(line.split()[1])
        except OSError:
            pass
    return n


def run(cmd, timeout=None, env=None):
    """Run `cmd`: wall seconds, peak private memory of its process tree in MB, exit code, output."""
    t = time.perf_counter()
    p = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env={**ENV, **(env or {})})
    peak, done = [0], threading.Event()

    def sample():
        while not done.is_set():
            peak[0] = max(peak[0], _anon_kb(p.pid))
            done.wait(0.002)

    th = threading.Thread(target=sample)
    th.start()
    try:
        out, err = p.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        p.kill()
        out, err = p.communicate()
        done.set(), th.join()
        return {"s": None, "mb": round(peak[0] / 1024, 1), "rc": "timeout", "out": "", "err": ""}
    dt = time.perf_counter() - t
    done.set(), th.join()
    return {"s": dt, "mb": round(peak[0] / 1024, 1), "rc": p.returncode, "out": out.decode(errors="replace"), "err": err.decode(errors="replace")[-600:]}


def cli(*args, **kw):
    return run([CLI, *map(str, args)], **kw)


def summary(runs):
    s = [r["s"] for r in runs if r["s"] is not None]
    return {"median_s": statistics.median(s) if s else None, "all_s": [None if r["s"] is None else round(r["s"], 6) for r in runs],
            "mb": statistics.median(r["mb"] for r in runs), "rc": runs[-1]["rc"]}


def save(name, value):
    DATA.mkdir(exist_ok=True)
    (DATA / name).write_text(json.dumps(value, indent=1) + "\n", encoding="utf-8")


def say(*a):
    print(*a, flush=True)
    sys.stdout.flush()
