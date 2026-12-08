#!/usr/bin/env python3
"""Maven Central bundle: sign, checksum and (optionally) upload the Maven files in dist/.
Standard library plus the `gpg` command.

    python packaging/maven_bundle.py --dist dist --out dist/maven-central-bundle.zip
    python packaging/maven_bundle.py --dist dist --out bundle.zip --upload      # release CI

Central Portal (central.sonatype.com) wants, for every artifact, the .jar, -sources.jar,
-javadoc.jar and .pom, each with a .asc signature and .md5 / .sha1 checksums, under
<group path>/<artifact>/<version>/. packaging/build.py makes the files; this adds the rest.

Environment:
  MAVEN_GPG_PASSPHRASE     passphrase of the signing key already imported into gpg
  MAVEN_CENTRAL_USERNAME   Central Portal user token name   (for --upload)
  MAVEN_CENTRAL_PASSWORD   Central Portal user token secret (for --upload)
--no-sign skips signing (a dry run: Central rejects unsigned bundles).
"""
from __future__ import annotations

import argparse
import base64
import hashlib
import os
import re
import subprocess
import sys
import urllib.request
import uuid
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from build import GROUP  # noqa: E402

KINDS = (".jar", "-sources.jar", "-javadoc.jar", ".pom")
UPLOAD = "https://central.sonatype.com/api/v1/publisher/upload"


def artifacts(dist: Path) -> dict[tuple[str, str], list[Path]]:
    """(artifact, version) -> its files; every artifact must have all four kinds."""
    found: dict[tuple[str, str], list[Path]] = {}
    for pom in sorted(dist.glob("*.pom")):
        m = re.match(r"^(.+?)-(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)\.pom$", pom.name)
        if not m:
            continue
        art, ver = m.groups()
        files = [dist / f"{art}-{ver}{k}" for k in KINDS]
        missing = [f.name for f in files if not f.is_file()]
        if missing:
            raise SystemExit(f"{art} {ver}: missing {', '.join(missing)}")
        found[(art, ver)] = files
    if not found:
        raise SystemExit(f"no Maven artifacts (*.pom) in {dist}")
    return found


def sign(f: Path) -> bytes:
    cmd = ["gpg", "--batch", "--yes", "--armor", "--detach-sign", "--output", "-"]
    if os.environ.get("MAVEN_GPG_PASSPHRASE"):
        cmd += ["--pinentry-mode", "loopback", "--passphrase-fd", "0"]
    r = subprocess.run(cmd + [str(f)], input=os.environ.get("MAVEN_GPG_PASSPHRASE", "").encode(), capture_output=True)
    if r.returncode != 0:
        raise SystemExit(f"gpg failed for {f.name}: {r.stderr.decode(errors='replace')}")
    return r.stdout


def bundle(dist: Path, out: Path, signed: bool = True) -> list[str]:
    entries = []
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        for (art, ver), files in artifacts(dist).items():
            prefix = f"{GROUP.replace('.', '/')}/{art}/{ver}/"
            for f in files:
                data = f.read_bytes()
                parts = {f.name: data,
                         f.name + ".md5": hashlib.md5(data).hexdigest().encode(),
                         f.name + ".sha1": hashlib.sha1(data).hexdigest().encode()}
                if signed:
                    parts[f.name + ".asc"] = sign(f)
                for name, content in parts.items():
                    z.writestr(prefix + name, content)
                    entries.append(prefix + name)
    return entries


def upload(path: Path, name: str) -> str:
    user, pw = os.environ.get("MAVEN_CENTRAL_USERNAME"), os.environ.get("MAVEN_CENTRAL_PASSWORD")
    if not (user and pw):
        raise SystemExit("MAVEN_CENTRAL_USERNAME / MAVEN_CENTRAL_PASSWORD are not set")
    boundary = uuid.uuid4().hex
    body = (f"--{boundary}\r\nContent-Disposition: form-data; name=\"bundle\"; filename=\"{path.name}\"\r\n"
            "Content-Type: application/octet-stream\r\n\r\n").encode() + path.read_bytes() + f"\r\n--{boundary}--\r\n".encode()
    req = urllib.request.Request(f"{UPLOAD}?publishingType=AUTOMATIC&name={name}", data=body, method="POST", headers={
        "Authorization": "Bearer " + base64.b64encode(f"{user}:{pw}".encode()).decode(),
        "Content-Type": f"multipart/form-data; boundary={boundary}",
    })
    with urllib.request.urlopen(req, timeout=300) as r:
        return r.read().decode()  # the deployment id


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--dist", type=Path, default=Path("dist"))
    ap.add_argument("--out", type=Path, default=Path("dist/maven-central-bundle.zip"))
    ap.add_argument("--no-sign", action="store_true")
    ap.add_argument("--upload", action="store_true")
    a = ap.parse_args()
    entries = bundle(a.dist, a.out, signed=not a.no_sign)
    print(f"{a.out}: {len(entries)} files")
    if a.upload:
        arts = artifacts(a.dist)
        ver = next(iter(arts))[1]
        print("deployment id:", upload(a.out, f"ifcnext-{ver}"))
        print("Central validates and publishes it; follow it at https://central.sonatype.com/publishing/deployments")


if __name__ == "__main__":
    main()
