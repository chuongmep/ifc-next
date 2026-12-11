#!/usr/bin/env python3
"""Write THIRD-PARTY-LICENSES.txt: the Rust crates compiled into the shipped binaries,
their license expressions and the license texts they ship. Standard library and cargo only.

    python packaging/third_party.py           # rewrite THIRD-PARTY-LICENSES.txt
    python packaging/third_party.py --check   # fail when it is out of date (CI)

Shipped binaries (the roots): ifcnext-ffi (the native library in every SDK package),
ifcnext-wasm (the WebAssembly module) and ifcnext-cli (the command line and the Docker
image). Their closure follows normal dependencies on every target platform; dev- and
build-dependencies and procedural macros (code that runs in the compiler and is not part
of the binary) are left out, together with what only they depend on.

License texts are the files each crate ships next to its Cargo.toml (LICENSE*, LICENCE*,
COPYING*, NOTICE*, COPYRIGHT*, a LICENSES/ folder, the `license-file` of the manifest).
A crate that ships none gets the text of its license copied from another crate of the
lock file that ships exactly that license, and the file says which. Identical texts
(ignoring whitespace) are printed once. build.py puts the file into every package.
"""
from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import textwrap
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "THIRD-PARTY-LICENSES.txt"

# root crate -> (short tag, what ships it)
SHIPPED = {
    "ifcnext-ffi": ("native", "the native library in the SDK packages (Python, Node.js and Bun, .NET, Java and Kotlin, Ruby, PHP, C and C++, Go)"),
    "ifcnext-wasm": ("web", "the WebAssembly module (ifcnext.wasm, ifcnext-mt.wasm)"),
    "ifcnext-cli": ("cli", "the ifcnext command line and the Docker image"),
}

LICENSE_FILE = re.compile(r"^(licen[cs]e|copying|notice|copyright)", re.IGNORECASE)
LICENSE_DIRS = ("LICENSES", "licenses", "LICENSE", "license")
RULE = "=" * 80


# ------------------------------------------------------------------ cargo

def cargo_metadata(root: Path = ROOT) -> dict:
    """`cargo metadata` for the workspace: offline first (no network needed when the crates
    are in the local registry), then online (CI downloads the locked crates)."""
    base = ["cargo", "metadata", "--format-version", "1", "--locked", "--manifest-path", str(root / "Cargo.toml")]
    err = ""
    for extra in (["--offline"], []):
        r = subprocess.run(base + extra, capture_output=True, text=True, encoding="utf-8")
        if r.returncode == 0:
            return json.loads(r.stdout)
        err = r.stderr
    sys.exit(f"cargo metadata failed:\n{err}")


def is_proc_macro(pkg: dict) -> bool:
    return any("proc-macro" in t.get("kind", []) for t in pkg.get("targets", []))


def closure(meta: dict, roots: list[str]) -> dict[str, set[str]]:
    """package id -> the roots (crate names) that compile it in, through normal
    dependencies only, never entering a procedural macro."""
    pkgs = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    by_name = {p["name"]: p["id"] for p in pkgs.values() if p["id"] in meta["workspace_members"]}
    used: dict[str, set[str]] = {}
    for root in roots:
        if root not in by_name:
            sys.exit(f"{root} is not a workspace member")
        stack, seen = [by_name[root]], set()
        while stack:
            pid = stack.pop()
            if pid in seen:
                continue
            seen.add(pid)
            used.setdefault(pid, set()).add(root)
            for dep in nodes[pid]["deps"]:
                kinds = [k.get("kind") for k in dep.get("dep_kinds", [{"kind": None}])]
                if None in kinds and not is_proc_macro(pkgs[dep["pkg"]]):
                    stack.append(dep["pkg"])
    return used


# ------------------------------------------------------------------ texts

def normalize(data: bytes) -> str:
    text = data.decode("utf-8", errors="replace").lstrip("\ufeff")
    lines = [line.rstrip() for line in text.replace("\r\n", "\n").replace("\r", "\n").split("\n")]
    return "\n".join(lines).strip("\n")


def same_key(text: str) -> str:
    """Texts that differ only in whitespace (line wrapping, indentation) are the same text."""
    return " ".join(text.split())


def license_files(pkg: dict) -> list[tuple[str, str]]:
    """(file name, text) for every license file the crate ships, sorted by name."""
    d = Path(pkg["manifest_path"]).parent
    found: dict[str, Path] = {}
    for p in d.iterdir():
        if p.is_file() and LICENSE_FILE.match(p.name):
            found[p.name] = p
        elif p.is_dir() and p.name in LICENSE_DIRS:
            for q in sorted(p.rglob("*")):
                if q.is_file():
                    found[q.relative_to(d).as_posix()] = q
    if pkg.get("license_file"):
        lf = (d / pkg["license_file"]).resolve()
        if lf.is_file():
            found.setdefault(Path(pkg["license_file"]).as_posix(), lf)
    out = []
    for name in sorted(found, key=str.lower):
        text = normalize(found[name].read_bytes())
        if text:
            out.append((name, text))
    return out


def spdx_ids(expr: str | None) -> list[str]:
    """License ids of an SPDX expression ('MIT/Apache-2.0' is the old spelling of OR)."""
    if not expr:
        return []
    ids = re.findall(r"[A-Za-z0-9.+-]+", expr.replace("/", " OR "))
    return [i for i in ids if i not in ("AND", "OR", "WITH") and not i.endswith("-exception")]


def matches_id(file_name: str, spdx: str) -> bool:
    """LICENSE-MIT, LICENSE-APACHE, LICENSE-ZLIB.md ... named after the license."""
    token = spdx.split("-")[0].upper()  # MIT, APACHE, ISC, ZLIB, BSD, ...
    m = re.match(r"LICEN[CS]E[-_.](.*)", Path(file_name).name.upper())
    return bool(m and m.group(1).startswith(token))


def fallback_text(spdx: str, packages: list[dict], skip: str) -> tuple[dict, str, str] | None:
    """A text of license `spdx` copied from another crate: one licensed exactly `spdx` that
    ships a single license file, else a file named after the license (LICENSE-MIT)."""
    cands = sorted((p for p in packages if p["source"] and p["id"] != skip), key=lambda p: (p["name"], p["version"]))
    for p in cands:
        if (p.get("license") or "").strip() == spdx:
            files = license_files(p)
            if len(files) == 1:
                return p, files[0][0], files[0][1]
    for p in cands:
        if spdx in spdx_ids(p.get("license")):
            for name, text in license_files(p):
                if matches_id(name, spdx):
                    return p, name, text
    return None


# ------------------------------------------------------------------ render

def render(meta: dict, roots: dict = SHIPPED) -> str:
    pkgs = {p["id"]: p for p in meta["packages"]}
    used = closure(meta, list(roots))
    crates = sorted((pkgs[i] for i in used if pkgs[i]["source"]), key=lambda p: (p["name"], p["version"]))

    texts: list[dict] = []  # {"text", "names" (file names), "users" (crates), "note"}
    index: dict[str, int] = {}
    rows, missing = [], []

    def add(text: str, name: str, user: str) -> int:
        key = same_key(text)
        if key not in index:
            index[key] = len(texts)
            texts.append({"text": text, "names": [], "users": [], "note": []})
        t = texts[index[key]]
        if name not in t["names"]:
            t["names"].append(name)
        if user not in t["users"]:
            t["users"].append(user)
        return index[key] + 1

    for p in crates:
        label = f"{p['name']} {p['version']}"
        refs = list(dict.fromkeys(add(text, name, label) for name, text in license_files(p)))
        if not refs:
            # AND: every license is needed; OR: the first one a text is found for
            expr = p.get("license") or ""
            every = bool(re.search(r"\bAND\b", expr))
            for spdx in spdx_ids(expr):
                fb = fallback_text(spdx, meta["packages"], p["id"])
                if fb is None:
                    if every:
                        missing.append(f"{label} ({spdx})")
                    continue
                src, name, text = fb
                n = add(text, name, label)
                authors = ", ".join(p.get("authors") or []) or "the authors of " + p["name"]
                texts[n - 1]["note"].append(
                    f"{label} ships no license file: its {spdx} text here is copied from "
                    f"{src['name']} {src['version']} ({name}); the copyright holders of {p['name']} are {authors}.")
                if n not in refs:
                    refs.append(n)
                if not every:
                    break
            if not refs and not every:
                missing.append(f"{label} ({expr or 'no license'})")
        tags = ",".join(roots[r][0] for r in roots if r in used[p["id"]])
        rows.append((p["name"], p["version"], p.get("license") or p.get("license_file") or "?", tags, refs))

    out = [
        "THIRD-PARTY SOFTWARE NOTICES AND LICENSES",
        "",
        "ifcnext is licensed LGPL-3.0-or-later (COPYING.LESSER, which builds on COPYING).",
        "Its binaries also contain the third-party Rust crates below, each under its own",
        "license. Used in:",
    ]
    for root, (tag, what) in roots.items():
        out += textwrap.wrap(f"[{tag}] {root}: {what}", 88, break_on_hyphens=False, initial_indent="  ", subsequent_indent="      ")
    out += [
        "Every binary also contains the Rust standard library (https://github.com/rust-lang/rust,",
        "MIT OR Apache-2.0).",
        "",
        "Generated by packaging/third_party.py from Cargo.lock; do not edit by hand.",
        f"{len(rows)} crates, {len(texts)} distinct license texts.",
        "",
    ]
    if missing:
        out += ["License text not found for: " + ", ".join(missing), ""]
    w = max(len(f"{n} {v}") for n, v, *_ in rows) if rows else 10
    lw = max(len(lic) for _, _, lic, *_ in rows) if rows else 10
    out.append(f"{'crate':<{w}}  {'license':<{lw}}  {'used in':<14}  texts")
    out.append(f"{'-' * w}  {'-' * lw}  {'-' * 14}  -----")
    for n, v, lic, tags, refs in rows:
        out.append(f"{n + ' ' + v:<{w}}  {lic:<{lw}}  {tags:<14}  {', '.join(map(str, refs)) or '-'}".rstrip())
    for i, t in enumerate(texts, 1):
        out += ["", "", RULE, f"[{i}] {', '.join(t['names'])}"]
        out += textwrap.wrap("used by: " + ", ".join(t["users"]), 80, break_on_hyphens=False, subsequent_indent="    ")
        for note in t["note"]:
            out += textwrap.wrap("note: " + note, 80, break_on_hyphens=False, subsequent_indent="    ")
        out += [RULE, "", t["text"]]
    return "\n".join(out) + "\n"


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--check", action="store_true", help=f"fail when {OUT.name} is out of date")
    ap.add_argument("--out", type=Path, default=OUT)
    a = ap.parse_args()
    text = render(cargo_metadata())
    if a.check:
        have = a.out.read_bytes().decode("utf-8").replace("\r\n", "\n") if a.out.is_file() else ""
        if have != text:
            sys.exit(f"{a.out.name} is out of date: run python packaging/third_party.py and commit it")
        print(f"{a.out.name} is up to date")
        return
    a.out.write_bytes(text.encode("utf-8"))
    counts = re.search(r"^\d+ crates, \d+ distinct license texts\.$", text, re.MULTILINE).group(0)
    print(f"wrote {a.out}: {counts}")
    missing = re.search(r"^License text not found for: .*$", text, re.MULTILINE)
    if missing:
        print(missing.group(0))


if __name__ == "__main__":
    main()
