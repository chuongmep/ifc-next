#!/usr/bin/env python3
"""One version for every package. Standard library only.

    python packaging/version.py                 print the version
    python packaging/version.py check           every file agrees
    python packaging/version.py check --tag v0.2.0   ... and matches the release tag
    python packaging/version.py set 0.2.0       write it everywhere (then commit, then tag v0.2.0)

The source of truth is [workspace.package] version in Cargo.toml. Wheels, NuGet, Maven,
gem, Composer and C archives take it from there at build time (packaging/build.py), so the
only other copies are the npm manifests, the workspace entries in Cargo.lock and the
version next to each path dependency on a workspace crate (crates.io needs one), in
Cargo.toml [workspace.dependencies] and in crates/*/Cargo.toml.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SEMVER = re.compile(r"^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(-[0-9A-Za-z.-]+)?$")
CARGO_WS = re.compile(r'(\[workspace\.package\][^\[]*?\bversion\s*=\s*")([^"]+)(")', re.S)
# The web package from a CDN and the one-script embed: (file, pattern with the version as group 2)
DOC_VERSIONS = [
    ("examples/web-viewer/index.html", re.compile(r"(@chuongmep/ifcnext-web@)(\d+\.\d+\.\d+)(/)")),
    # the version it pins the other files to
    ("bindings/web/ifcnext-embed.js", re.compile(r'(var VERSION = ")(\d+\.\d+\.\d+)(")')),
    # the version shown at the top of the docs site
    ("website/src/lib/site.ts", re.compile(r'(export const VERSION = ")(\d+\.\d+\.\d+)(")')),
]
# The same with MAJOR.MINOR only: the short embed URL (@chuongmep/ifcnext-web@0.3), which takes
# every patch release of that minor version.
MINOR_VERSIONS = [
    (rel, re.compile(r'(@chuongmep/ifcnext-web@)(\d+\.\d+)(")'))
    for rel in (
        "bindings/web/ifcnext-embed.js",
        "bindings/web/README.md",
        "examples/web-embed/index.html",
        "examples/web-embed/README.md",
    )
]
# `ifcnext-x = "0.5"` and `ifcnext = { version = "0.5"`: what the docs tell a Rust user to write
MINOR_VERSIONS += [
    (rel, re.compile(r'(\bifcnext[a-z-]* = (?:\{ version = )?")(\d+\.\d+)(")'))
    for rel in (
        "bindings/README.md",
        "crates/ifcnext/README.md",
        "crates/ifcnext/src/lib.rs",
        "crates/ifcnext-clash/README.md",
        "crates/ifcnext-core/README.md",
        "crates/ifcnext-edit/README.md",
        "crates/ifcnext-write/README.md",
        "website/tools/sdk-pages.mjs",
    )
]
# The docs (website/): package and archive names, install commands and example outputs that carry the
# version, wherever they are in a page. "Since 0.7.0" in prose is not one of them.
DOCS = "website/src/content/docs"
DOCS_FULL = re.compile(
    r"""(\bifcnext(?:-[a-z]+)*[ @:-]|IFCNEXT_VERSION=|"ifcnext/ifcnext":\ "|<version>|bindings/go(?:/|@)v|--branch\ v
    |"title":"ifcnext\ IFC\ query\ server","version":"|(?<=GitHub\ Container\ Registry)[^`\n]*`|标签为版本号（如\ `)(\d+\.\d+\.\d+)()""", re.X)
DOCS_MINOR = re.compile(r'(@chuongmep/ifcnext-web@|\bifcnext[a-z-]* = (?:\{ version = )?")(\d+\.\d+)(")')


def minor(version: str) -> str:
    return ".".join(version.split(".")[:2])


# `ifcnext-x = { ..., path = "...", version = "X.Y.Z", ... }`: a workspace crate as a dependency
INTERNAL_DEP = re.compile(r'^((ifcnext[\w-]*)\s*=\s*\{[^}\n]*\bpath\s*=\s*"[^"]*"[^}\n]*\bversion\s*=\s*")([^"]+)(")', re.M)


def docs_hash(text: str) -> str:
    """What a translation records of the English page it follows (mdxHash in website/tools/lib.mjs)."""
    body = re.sub(r"\A---\n.*?\n---\n", "", text, count=1, flags=re.S)
    return hashlib.sha1(body.strip().encode()).hexdigest()[:12]


def set_docs_version(new: str, root: Path) -> list[str]:
    """Write the version in the docs. A translation that was up to date with its English page stays so."""
    changed = []
    for page in sorted((root / DOCS / "en").glob("*.mdx")):
        files = {p: p.read_text(encoding="utf-8") for p in sorted((root / DOCS).glob(f"*/{page.name}"))}
        out = {p: DOCS_MINOR.sub(lambda m: m.group(1) + minor(new) + m.group(3), DOCS_FULL.sub(lambda m: m.group(1) + new, t)) for p, t in files.items()}
        was, now = docs_hash(files[page]), docs_hash(out[page])
        for p, text in out.items():
            text = text.replace(f'source: "{was}"', f'source: "{now}"', 1)
            if text != files[p]:
                p.write_text(text, encoding="utf-8", newline="\n")
                changed.append(p.relative_to(root).as_posix())
    return changed


def manifests(root: Path) -> list[Path]:
    """Cargo.toml files that may name a workspace crate with a version."""
    return [root / "Cargo.toml", *sorted((root / "crates").glob("*/Cargo.toml"))]


def workspace_crates(root: Path) -> list[str]:
    names = []
    for toml in sorted((root / "crates").glob("*/Cargo.toml")):
        text = toml.read_text(encoding="utf-8")
        if re.search(r"^version\.workspace\s*=\s*true", text, re.M):
            m = re.search(r'^name\s*=\s*"([^"]+)"', text, re.M)
            if m:
                names.append(m.group(1))
    return names


def read_all(root: Path = ROOT) -> dict[str, str]:
    """Every place a version is written -> the version found there."""
    found = {}
    m = CARGO_WS.search((root / "Cargo.toml").read_text(encoding="utf-8"))
    if not m:
        raise SystemExit("Cargo.toml: no [workspace.package] version")
    found["Cargo.toml"] = m.group(2)
    for toml in manifests(root):
        for d in INTERNAL_DEP.finditer(toml.read_text(encoding="utf-8")):
            found[f"{toml.relative_to(root).as_posix()} (dependency {d.group(2)})"] = d.group(3)
    for rel in ("bindings/node/package.json", "bindings/web/package.json"):
        pkg = root / rel
        if pkg.exists():
            found[rel] = json.loads(pkg.read_text(encoding="utf-8"))["version"]
    lock = root / "bindings" / "node" / "package-lock.json"
    if lock.exists():
        d = json.loads(lock.read_text(encoding="utf-8"))
        found["bindings/node/package-lock.json"] = d.get("version", "")
        found["bindings/node/package-lock.json (packages[''])"] = d.get("packages", {}).get("", {}).get("version", "")
    cl = root / "Cargo.lock"
    if cl.exists():
        text = cl.read_text(encoding="utf-8")
        for name in workspace_crates(root):
            m = re.search(r'\[\[package\]\]\nname = "%s"\nversion = "([^"]+)"' % re.escape(name), text)
            if m:
                found[f"Cargo.lock ({name})"] = m.group(1)
    for i, (rel, pat) in enumerate(DOC_VERSIONS):
        p = root / rel
        if p.exists():
            m = pat.search(p.read_text(encoding="utf-8"))
            found[f"{rel} (example {i + 1})"] = m.group(2) if m else "missing"
    want = found["Cargo.toml"]
    for rel, pat in MINOR_VERSIONS:
        p = root / rel
        if p.exists():
            seen = {m.group(2) for m in pat.finditer(p.read_text(encoding="utf-8"))}
            # compared as MAJOR.MINOR: stands for the full version when they agree
            found[f"{rel} (MAJOR.MINOR)"] = want if seen == {minor(want)} else ", ".join(sorted(seen)) or "missing"
    for p in sorted((root / DOCS).glob("*/*.mdx")):
        text = p.read_text(encoding="utf-8")
        full = {m.group(2) for m in DOCS_FULL.finditer(text)} - {want}
        short = {m.group(2) for m in DOCS_MINOR.finditer(text)} - {minor(want)}
        found[p.relative_to(root).as_posix()] = ", ".join(sorted(full | short)) or want
    return found


def check(root: Path = ROOT, tag: str | None = None) -> list[str]:
    """Problems found; empty when everything agrees."""
    found = read_all(root)
    want = found["Cargo.toml"]
    problems = []
    if not SEMVER.match(want):
        problems.append(f"Cargo.toml: {want!r} is not semantic versioning (X.Y.Z)")
    for where, v in found.items():
        if v != want:
            problems.append(f"{where}: {v!r}, expected {want!r} (run: python packaging/version.py set {want})")
    if tag is not None:
        t = tag.removeprefix("refs/tags/")
        if t != f"v{want}":
            problems.append(f"tag {t!r} does not match the version {want!r}: tag v{want}, or set the version first")
    return problems


def set_version(new: str, root: Path = ROOT) -> list[str]:
    if not SEMVER.match(new):
        raise SystemExit(f"{new!r} is not semantic versioning (X.Y.Z)")
    changed = []
    p = root / "Cargo.toml"
    text = p.read_text(encoding="utf-8")
    p.write_text(CARGO_WS.sub(lambda m: m.group(1) + new + m.group(3), text, count=1), encoding="utf-8", newline="\n")
    changed.append("Cargo.toml")
    for toml in manifests(root):
        text = toml.read_text(encoding="utf-8")
        out = INTERNAL_DEP.sub(lambda m: m.group(1) + new + m.group(4), text)
        if out != text:
            toml.write_text(out, encoding="utf-8", newline="\n")
            changed.append(f"{toml.relative_to(root).as_posix()} (dependencies)")
    for name in ("package.json", "package-lock.json", "../web/package.json"):
        p = root / "bindings" / "node" / name
        if not p.exists():
            continue
        d = json.loads(p.read_text(encoding="utf-8"))
        d["version"] = new
        if name == "package-lock.json" and "" in d.get("packages", {}):
            d["packages"][""]["version"] = new
        p.write_text(json.dumps(d, indent=2, ensure_ascii=False) + "\n", encoding="utf-8", newline="\n")
        changed.append(p.resolve().relative_to(root.resolve()).as_posix())
    p = root / "Cargo.lock"
    if p.exists():
        text = p.read_text(encoding="utf-8")
        for crate in workspace_crates(root):
            text = re.sub(r'(\[\[package\]\]\nname = "%s"\nversion = ")[^"]+(")' % re.escape(crate), lambda m: m.group(1) + new + m.group(2), text)
        p.write_text(text, encoding="utf-8", newline="\n")
        changed.append("Cargo.lock")
    for rel, pat in DOC_VERSIONS:
        p = root / rel
        if p.exists():
            text = p.read_text(encoding="utf-8")
            out = pat.sub(lambda m: m.group(1) + new + m.group(3), text)
            if out != text:
                p.write_text(out, encoding="utf-8", newline="\n")
                changed.append(rel)
    for rel, pat in MINOR_VERSIONS:
        p = root / rel
        if p.exists():
            text = p.read_text(encoding="utf-8")
            out = pat.sub(lambda m: m.group(1) + minor(new) + m.group(3), text)
            if out != text:
                p.write_text(out, encoding="utf-8", newline="\n")
                changed.append(f"{rel} (MAJOR.MINOR)")
    return changed + set_docs_version(new, root)


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd")
    c = sub.add_parser("check")
    c.add_argument("--tag", help="release tag (vX.Y.Z or refs/tags/vX.Y.Z) that must match")
    s = sub.add_parser("set")
    s.add_argument("version")
    a = ap.parse_args()
    if a.cmd == "set":
        for f in set_version(a.version):
            print(f"  {f}")
        print(f"version {a.version}. Next: commit, then tag v{a.version} and push the tag.")
    elif a.cmd == "check":
        problems = check(tag=a.tag)
        for p in problems:
            print(f"error: {p}")
        if problems:
            sys.exit(1)
        print(f"version {read_all()['Cargo.toml']}: consistent" + (f", matches {a.tag}" if a.tag else ""))
    else:
        print(read_all()["Cargo.toml"])


if __name__ == "__main__":
    main()
