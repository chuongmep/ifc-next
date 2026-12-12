#!/usr/bin/env python3
"""Publish every crate of the workspace to crates.io, in dependency order. Standard library only.

    python packaging/publish_crates.py --dry-run    package and verify them all, upload nothing
    python packaging/publish_crates.py --list       print the crates, in the order they go out
    python packaging/publish_crates.py              publish (CARGO_REGISTRY_TOKEN must be set)

The crates are the workspace members without `publish = false`, read from `cargo metadata`,
so a new crate is published as soon as it drops that line. A crate goes out after the
workspace crates it depends on (dev-dependencies do not count: cargo drops the ones that
are only a path). A version already on crates.io is skipped, so a failed release can be
run again. crates.io limits how fast new crates may be created: when it answers 429 the
script waits for the time it names (at most an hour) and tries again.
"""
from __future__ import annotations

import argparse
import email.utils
import json
import re
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
API = "https://crates.io/api/v1/crates"
AGENT = "ifcnext-release-ci"
WAIT_MAX = 3600


def metadata(root: Path = ROOT) -> dict:
    out = subprocess.run(["cargo", "metadata", "--format-version", "1", "--no-deps", "--locked", "--manifest-path", str(root / "Cargo.toml")],
                         check=True, capture_output=True, text=True).stdout
    return json.loads(out)


def publish_order(meta: dict) -> list[tuple[str, str]]:
    """(name, version) of every publishable workspace crate, dependencies first."""
    members = set(meta["workspace_members"])
    pkgs = {p["name"]: p for p in meta["packages"] if p["id"] in members and p.get("publish") != []}
    deps = {name: {d["name"] for d in p["dependencies"] if d.get("kind") != "dev" and d["name"] in pkgs and d["name"] != name}
            for name, p in pkgs.items()}
    for name, p in pkgs.items():
        for d in p["dependencies"]:
            if d.get("kind") != "dev" and d["name"] not in pkgs and d.get("path"):
                sys.exit(f"{name} depends on the workspace crate {d['name']}, which is not published (publish = false)")
    order: list[str] = []
    while len(order) < len(pkgs):
        ready = sorted(n for n in pkgs if n not in order and deps[n] <= set(order))
        if not ready:
            sys.exit(f"dependency cycle among {sorted(set(pkgs) - set(order))}")
        order.extend(ready)
    return [(n, pkgs[n]["version"]) for n in order]


def published(name: str, version: str) -> bool:
    req = urllib.request.Request(f"{API}/{name}/{version}", headers={"User-Agent": AGENT})
    try:
        with urllib.request.urlopen(req, timeout=30) as r:
            return r.status == 200
    except urllib.error.HTTPError as e:
        if e.code == 404:
            return False
        raise


def retry_after(output: str) -> float | None:
    """Seconds to wait when crates.io refused a new crate for now (429), else None."""
    if "429" not in output and "Too Many Requests" not in output:
        return None
    m = re.search(r"try again after ([A-Z][a-z]{2}, \d{1,2} [A-Z][a-z]{2} \d{4} \d{2}:\d{2}:\d{2} GMT)", output)
    if m:
        return max(0.0, email.utils.parsedate_to_datetime(m.group(1)).timestamp() - time.time()) + 5
    return 600.0


def publish(name: str, version: str) -> None:
    waited = 0.0
    while True:
        p = subprocess.run(["cargo", "publish", "-p", name, "--locked"], cwd=ROOT, capture_output=True, text=True)
        sys.stdout.write(p.stdout)
        sys.stderr.write(p.stderr)
        if p.returncode == 0:
            return
        wait = retry_after(p.stdout + p.stderr)
        if wait is None or waited + wait > WAIT_MAX:
            sys.exit(f"cargo publish -p {name} failed")
        print(f"crates.io rate limit: {name} {version} again in {wait:.0f} s", flush=True)
        time.sleep(wait)
        waited += wait


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--dry-run", action="store_true", help="package and verify every crate, upload nothing")
    ap.add_argument("--list", action="store_true", help="print the crates in publishing order")
    a = ap.parse_args()
    order = publish_order(metadata())
    if a.list:
        for name, version in order:
            print(f"{name} {version}")
        return
    if a.dry_run:
        # one command for the set: cargo verifies each crate against the others, packaged
        subprocess.run(["cargo", "publish", "--workspace", "--dry-run", "--locked"], cwd=ROOT, check=True)
        return
    for name, version in order:
        if published(name, version):
            print(f"::notice::{name} {version} is already on crates.io, skipped", flush=True)
            continue
        print(f"== {name} {version}", flush=True)
        publish(name, version)


if __name__ == "__main__":
    main()
