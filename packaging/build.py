#!/usr/bin/env python3
"""Build every ifcnext package from prebuilt native libraries. Standard library only.

    python packaging/build.py --natives natives --out dist [--only python,npm,...]

`natives/<rid>/` holds one platform's build output, rid = <os>-<arch>:
win-x64, win-arm64, linux-x64, linux-arm64, osx-x64, osx-arm64. Each folder holds the
shared library (ifcnext.dll / libifcnext.so / libifcnext.dylib) and, for C and C++
users, the static and import libraries. CI fills it (.github/workflows/ci.yml); locally
`--natives-from-target` uses target/release for this machine only.

Packages (each skipped when its tool is missing, unless --strict):
  python  wheels, one per platform, the library inside     pip install ifcnext
  npm     one package with every platform's library          npm install @chuongmep/ifcnext
  nuget   runtimes/<rid>/native/ per platform                 dotnet add package Ifcnext
  maven   jar with /native/<rid>/, sources, javadoc, pom     io.github.chuongmep:ifcnext
  gem     one gem with every platform (needs gem)             gem install ifcnext
  php     zip: Ifcnext.php + composer.json + native/          composer / require
  c       zip per platform: headers + libraries               C and C++
  cli     the ifcnext executable per platform (--cli DIR)      zip (Windows) / tar.gz
The binding sources in bindings/ are copied as they are: one source of truth.
Every package carries COPYING, COPYING.LESSER and THIRD-PARTY-LICENSES.txt (wheel:
.dist-info/licenses/, jars: META-INF/, the others: the package root).
"""
from __future__ import annotations

import argparse
import base64
import hashlib
import io
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
B = ROOT / "bindings"
REPO_URL = "https://github.com/chuongmep/ifc-next"
SUMMARY = "Fast IFC (BIM) queries: open multi-GB models in milliseconds, filter, group and stream elements"
LICENSE = "LGPL-3.0-or-later"
DOCS_URL = "https://ifc-next.pages.dev"
# Python versions: the oldest one CI tests (Requires-Python), and every one listed on PyPI
PY_MIN = "3.9"
PY_VERSIONS = ("3.9", "3.10", "3.11", "3.12", "3.13", "3.14")
PY_CLASSIFIERS = (
    "Development Status :: 4 - Beta",
    "Intended Audience :: Developers",
    "Intended Audience :: Science/Research",
    "Operating System :: Microsoft :: Windows",
    "Operating System :: POSIX :: Linux",
    "Operating System :: MacOS",
    "Programming Language :: Python :: 3",
    "Programming Language :: Python :: 3 :: Only",
    *(f"Programming Language :: Python :: {v}" for v in PY_VERSIONS),
    "Programming Language :: Rust",
    "Topic :: Scientific/Engineering",
    "Topic :: Software Development :: Libraries",
    "Typing :: Typed",
)
# In every package: the LGPL (COPYING.LESSER) with the GPL it builds on (COPYING), and the
# licenses of the Rust crates compiled into the native library (packaging/third_party.py).
LICENSE_FILES = ("COPYING", "COPYING.LESSER", "THIRD-PARTY-LICENSES.txt")


def license_files() -> list[Path]:
    paths = [ROOT / n for n in LICENSE_FILES]
    for p in paths:
        if not p.is_file():
            sys.exit(f"{p} is missing (THIRD-PARTY-LICENSES.txt: python packaging/third_party.py)")
    return paths

SHARED = {"win": "ifcnext.dll", "linux": "libifcnext.so", "osx": "libifcnext.dylib"}
WHEEL_TAG = {
    "win-x64": "win_amd64",
    "win-arm64": "win_arm64",
    "linux-x64": "manylinux_2_17_x86_64.manylinux2014_x86_64",
    "linux-arm64": "manylinux_2_17_aarch64.manylinux2014_aarch64",
    "osx-x64": "macosx_10_12_x86_64",
    "osx-arm64": "macosx_11_0_arm64",
}


def version() -> str:
    m = re.search(r'\[workspace\.package\][^\[]*?version\s*=\s*"([^"]+)"', (ROOT / "Cargo.toml").read_text())
    if not m:
        sys.exit("version not found in Cargo.toml [workspace.package]")
    return m.group(1)


def shared_lib(natives: Path, rid: str) -> Path:
    return natives / rid / SHARED[rid.split("-")[0]]


def rids(natives: Path) -> list[str]:
    found = [r for r in WHEEL_TAG if shared_lib(natives, r).is_file()]
    if not found:
        sys.exit(f"no native libraries in {natives} (expected {natives}/<rid>/ifcnext.dll|libifcnext.so|libifcnext.dylib)")
    return found


# musl Linux builds (natives/linux-musl-<arch>/libifcnext.so), optional. The Java, Ruby and
# PHP loaders look for native/linux-musl-<arch>/ on musl libc and never load the glibc build.
MUSL_RIDS = ("linux-musl-x64", "linux-musl-arm64")


def rids_with_musl(natives: Path) -> list[str]:
    return rids(natives) + [r for r in MUSL_RIDS if shared_lib(natives, r).is_file()]


def readme(lang: str, install: str, usage: str) -> str:
    return f"""# ifcnext for {lang}

{SUMMARY}. The native library for your platform is included: no compiler, no setup.

```
{install}
```

```
{usage}
```

Documentation: {REPO_URL} (site/docs/sdk-*.html).

License: {LICENSE} (COPYING.LESSER and COPYING). The licenses of the third-party
code in the native library are in THIRD-PARTY-LICENSES.txt.
"""


def run(cmd: list[str], cwd: Path | None = None) -> None:
    print("  $", " ".join(map(str, cmd)))
    subprocess.run([str(c) for c in cmd], cwd=cwd, check=True, shell=os.name == "nt" and cmd[0] in ("npm", "gem", "kotlinc"))


def tool(name: str) -> bool:
    return shutil.which(name) is not None


# ------------------------------------------------------------------ python

def wheel(natives: Path, out: Path, rid: str, ver: str) -> Path:
    tag = WHEEL_TAG[rid]
    name = f"ifcnext-{ver}-py3-none-{tag}.whl"
    di = f"ifcnext-{ver}.dist-info"
    lib = shared_lib(natives, rid)
    files: dict[str, bytes] = {
        "ifcnext/__init__.py": (B / "python" / "ifcnext.py").read_bytes(),
        "ifcnext/py.typed": b"",  # PEP 561: the package ships its own type hints
        f"ifcnext/native/{rid}/{lib.name}": lib.read_bytes(),
    }
    # PEP 639: license files in .dist-info/licenses/, named by License-File
    for p in license_files():
        files[f"{di}/licenses/{p.name}"] = p.read_bytes()
    meta = "\n".join([
        "Metadata-Version: 2.4",
        "Name: ifcnext",
        f"Version: {ver}",
        f"Summary: {SUMMARY}",
        "Author: ifcnext contributors",
        # PEP 753: well-known labels, shown in the sidebar on pypi.org
        f"Project-URL: Homepage, {REPO_URL}",
        f"Project-URL: Documentation, {DOCS_URL}/docs/sdk-python.html",
        f"Project-URL: Source, {REPO_URL}",
        f"Project-URL: Issues, {REPO_URL}/issues",
        f"Project-URL: Changelog, {REPO_URL}/blob/main/CHANGELOG.md",
        # PEP 639: an SPDX expression replaces License: and the license classifiers
        f"License-Expression: {LICENSE}",
        *(f"License-File: {n}" for n in LICENSE_FILES),
        "Keywords: ifc,bim,step,building,openbim",
        *(f"Classifier: {c}" for c in PY_CLASSIFIERS),
        f"Requires-Python: >={PY_MIN}",
        "Description-Content-Type: text/markdown",
        "",
        # the page on pypi.org; bindings/python/test_ifcnext.py runs its examples
        (B / "python" / "README.md").read_text(encoding="utf-8"),
    ])
    files[f"{di}/METADATA"] = meta.encode()
    files[f"{di}/WHEEL"] = f"Wheel-Version: 1.0\nGenerator: ifcnext packaging/build.py\nRoot-Is-Purelib: false\nTag: py3-none-{tag}\n".encode()
    record = []
    for path, data in files.items():
        digest = base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=").decode()
        record.append(f"{path},sha256={digest},{len(data)}")
    record.append(f"{di}/RECORD,,")
    files[f"{di}/RECORD"] = ("\n".join(record) + "\n").encode()
    dest = out / name
    with zipfile.ZipFile(dest, "w", zipfile.ZIP_DEFLATED) as z:
        for path, data in files.items():
            info = zipfile.ZipInfo(path, date_time=(2026, 1, 1, 0, 0, 0))
            info.external_attr = 0o755 << 16 if path.endswith((".so", ".dylib", ".dll")) else 0o644 << 16
            info.compress_type = zipfile.ZIP_DEFLATED
            z.writestr(info, data)
    return dest


def build_python(natives: Path, out: Path, ver: str) -> list[Path]:
    return [wheel(natives, out, r, ver) for r in rids(natives)]


# ------------------------------------------------------------------ npm

def build_npm(natives: Path, out: Path, ver: str) -> list[Path]:
    with tempfile.TemporaryDirectory() as t:
        st = Path(t) / "ifcnext"
        st.mkdir()
        for f in ("ifcnext.js", "ifcnext.d.ts"):
            shutil.copy(B / "node" / f, st / f)
        pkg = json.loads((B / "node" / "package.json").read_text())
        pkg["version"] = ver
        pkg.pop("scripts", None)
        for p in license_files():
            shutil.copy(p, st / p.name)
        pkg["files"] = ["ifcnext.js", "ifcnext.d.ts", "native/", "README.md", *LICENSE_FILES]
        (st / "package.json").write_text(json.dumps(pkg, indent=2) + "\n")
        name = pkg["name"]  # @chuongmep/ifcnext: npm refuses "ifcnext" as too close to "i18next"
        usage = f'const ifcnext = require("{name}");\nconst m = ifcnext.open("model.ifc");\nconsole.log(m.count({{ types: ["IfcWall"] }}));\nfor (const rec of m.elements({{ types: ["IfcDoor"], select: ["id", "name"] }})) console.log(rec);\nm.close();'
        (st / "README.md").write_text(readme("Node.js and Bun", f"npm install {name}      # or: bun add {name}", usage))
        for r in rids(natives):
            d = st / "native" / r
            d.mkdir(parents=True)
            shutil.copy(shared_lib(natives, r), d)
        run(["npm", "pack", "--pack-destination", str(out)], cwd=st)
    # npm names a scoped package's file chuongmep-ifcnext-X.tgz; keep the plain name the
    # release workflow and the install tests use
    packed = out / f"{name.lstrip('@').replace('/', '-')}-{ver}.tgz"
    dest = out / f"ifcnext-{ver}.tgz"
    if packed != dest:
        packed.replace(dest)
    return [dest]


# ------------------------------------------------------------------ nuget

def build_nuget(natives: Path, out: Path, ver: str) -> list[Path]:
    with tempfile.TemporaryDirectory() as t:
        st = Path(t)
        usage = 'using var m = Ifcnext.Model.Open("model.ifc");\nConsole.WriteLine(m.Count(types: new[] { "IfcWall" }));'
        (st / "README.md").write_text(readme(".NET (C#, F#, VB)", "dotnet add package Ifcnext", usage))
        items = []
        for r in rids(natives):
            items.append(f'    <None Include="{shared_lib(natives, r)}" Pack="true" PackagePath="runtimes/{r}/native/" />')
        for p in license_files():  # beside PackageLicenseExpression, at the package root
            items.append(f'    <None Include="{p}" Pack="true" PackagePath="/" />')
        (st / "Ifcnext.csproj").write_text(f"""<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>net8.0</TargetFramework>
    <AllowUnsafeBlocks>true</AllowUnsafeBlocks>
    <Nullable>enable</Nullable>
    <ImplicitUsings>disable</ImplicitUsings>
    <!-- Ifcnext.xml in lib/net8.0/: IntelliSense shows the API docs -->
    <GenerateDocumentationFile>true</GenerateDocumentationFile>
    <PackageId>Ifcnext</PackageId>
    <Version>{ver}</Version>
    <Authors>ifcnext contributors</Authors>
    <Description>{SUMMARY}. The native library for Windows, Linux and macOS is included.</Description>
    <PackageTags>ifc;bim;step;revit;building</PackageTags>
    <PackageLicenseExpression>{LICENSE}</PackageLicenseExpression>
    <PackageReadmeFile>README.md</PackageReadmeFile>
    <RepositoryUrl>{REPO_URL}</RepositoryUrl>
    <PackageProjectUrl>{REPO_URL}</PackageProjectUrl>
    <IncludeSymbols>false</IncludeSymbols>
  </PropertyGroup>
  <ItemGroup>
    <Compile Include="{B / 'dotnet' / 'Ifcnext.cs'}" />
    <None Include="README.md" Pack="true" PackagePath="/" />
{chr(10).join(items)}
  </ItemGroup>
</Project>
""")
        run(["dotnet", "pack", str(st / "Ifcnext.csproj"), "-c", "Release", "-o", str(out), "-nologo", "-v", "q"])
    return [out / f"Ifcnext.{ver}.nupkg"]


# ------------------------------------------------------------------ maven (java + kotlin)

GROUP = "io.github.chuongmep"  # Maven Central namespace, verified through the GitHub account


def build_maven(natives: Path, out: Path, ver: str) -> list[Path]:
    """Jars, sources and javadoc jars and POMs: everything Maven Central requires
    (packaging/maven_bundle.py adds the signatures and checksums)."""
    made = []
    java_src = B / "java" / "src" / "dev" / "ifcnext" / "Ifcnext.java"
    with tempfile.TemporaryDirectory() as t:
        t = Path(t)
        cls = t / "classes"
        run(["javac", "--release", "22", "-d", cls, java_src])
        for r in rids_with_musl(natives):
            d = cls / "native" / r
            d.mkdir(parents=True)
            shutil.copy(shared_lib(natives, r), d)
        manifest = f"Manifest-Version: 1.0\nImplementation-Title: ifcnext\nImplementation-Version: {ver}\nEnable-Native-Access: ALL-UNNAMED\n"
        made += maven_artifact(out, "ifcnext", ver, cls, {"dev/ifcnext/Ifcnext.java": java_src.read_bytes()},
                               javadoc_dir(t / "javadoc", [java_src]), "", manifest)
        if tool("kotlinc"):
            kcls = t / "kclasses"
            kt = B / "kotlin" / "src" / "Ifcnext.kt"
            run(["kotlinc", kt, "-cp", cls, "-d", kcls])
            dep = f"<dependencies><dependency><groupId>{GROUP}</groupId><artifactId>ifcnext</artifactId><version>{ver}</version></dependency></dependencies>"
            made += maven_artifact(out, "ifcnext-kotlin", ver, kcls, {"dev/ifcnext/kotlin/Ifcnext.kt": kt.read_bytes()},
                                   None, dep, f"Manifest-Version: 1.0\nImplementation-Version: {ver}\n")
        else:
            print("  (kotlinc not found: skipping the Kotlin jar)")
    return made


def javadoc_dir(dest: Path, sources: list[Path]) -> Path | None:
    if not tool("javadoc"):
        return None
    run(["javadoc", "-quiet", "-Xdoclint:none", "--release", "22", "-d", dest, *sources])
    return dest


def maven_artifact(out: Path, artifact: str, ver: str, classes: Path, sources: dict[str, bytes], javadoc: Path | None, deps: str, manifest: str) -> list[Path]:
    base = out / f"{artifact}-{ver}"
    jar, src, doc, pom_file = (Path(f"{base}{s}") for s in (".jar", "-sources.jar", "-javadoc.jar", ".pom"))
    licenses = {f"META-INF/{p.name}": p.read_bytes() for p in license_files()}  # in every jar
    zip_dir(classes, jar, {"META-INF/MANIFEST.MF": manifest.encode(), **licenses})
    with zipfile.ZipFile(src, "w", zipfile.ZIP_DEFLATED) as z:
        for name, data in {**sources, **licenses}.items():
            z.writestr(name, data)
    if javadoc:
        zip_dir(javadoc, doc, licenses)
    else:  # Central accepts a placeholder when there is no generated documentation
        with zipfile.ZipFile(doc, "w", zipfile.ZIP_DEFLATED) as z:
            z.writestr("README.md", f"API documentation: {REPO_URL} (site/docs/sdk-*.html)\n")
            for name, data in licenses.items():
                z.writestr(name, data)
    pom_file.write_text(pom(artifact, ver, "jar", deps), encoding="utf-8")
    return [jar, src, doc, pom_file]


def pom(artifact: str, ver: str, packaging: str, deps: str) -> str:
    owner = REPO_URL.rstrip("/").split("/")[-2]
    return f"""<?xml version="1.0" encoding="UTF-8"?>
<project xmlns="http://maven.apache.org/POM/4.0.0" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"
         xsi:schemaLocation="http://maven.apache.org/POM/4.0.0 https://maven.apache.org/xsd/maven-4.0.0.xsd">
  <modelVersion>4.0.0</modelVersion>
  <groupId>{GROUP}</groupId>
  <artifactId>{artifact}</artifactId>
  <version>{ver}</version>
  <packaging>{packaging}</packaging>
  <name>{artifact}</name>
  <description>{SUMMARY}</description>
  <url>{REPO_URL}</url>
  <licenses><license><name>{LICENSE}</name><url>https://www.gnu.org/licenses/lgpl-3.0.html</url></license></licenses>
  <developers><developer><id>{owner}</id><name>{owner}</name><url>https://github.com/{owner}</url></developer></developers>
  <scm>
    <url>{REPO_URL}</url>
    <connection>scm:git:{REPO_URL}.git</connection>
    <developerConnection>scm:git:{REPO_URL}.git</developerConnection>
  </scm>
  {deps}
</project>
"""


def zip_dir(src: Path, dest: Path, extra: dict[str, bytes]) -> None:
    with zipfile.ZipFile(dest, "w", zipfile.ZIP_DEFLATED) as z:
        for name, data in extra.items():
            z.writestr(name, data)
        for p in sorted(src.rglob("*")):
            if p.is_file():
                z.write(p, p.relative_to(src).as_posix())


# ------------------------------------------------------------------ gem

def build_gem(natives: Path, out: Path, ver: str) -> list[Path]:
    with tempfile.TemporaryDirectory() as t:
        st = Path(t)
        (st / "lib").mkdir()
        shutil.copy(B / "ruby" / "ifcnext.rb", st / "lib" / "ifcnext.rb")
        shutil.copytree(B / "ruby" / "sig", st / "sig")  # RBS signatures (sig/ifcnext.rbs)
        for r in rids_with_musl(natives):
            d = st / "lib" / "native" / r
            d.mkdir(parents=True)
            shutil.copy(shared_lib(natives, r), d)
        usage = 'require "ifcnext"\nIfcnext.open("model.ifc") { |m| puts m.count(types: ["IfcWall"]) }'
        (st / "README.md").write_text(readme("Ruby", "gem install ifcnext", usage))
        for p in license_files():
            shutil.copy(p, st / p.name)
        (st / "ifcnext.gemspec").write_text(f"""Gem::Specification.new do |s|
  s.name = "ifcnext"
  s.version = "{ver}"
  s.summary = "{SUMMARY}"
  s.description = "ifcnext for Ruby over the ifcnext C ABI (Fiddle). The native library for Windows, Linux and macOS is included."
  s.authors = ["ifcnext contributors"]
  s.homepage = "{REPO_URL}"
  s.license = "{LICENSE}"
  s.required_ruby_version = ">= 3.1"
  s.files = Dir["lib/**/*", "sig/**/*.rbs", "README.md"] + {json.dumps(list(LICENSE_FILES))}
  s.require_paths = ["lib"]
end
""")
        run(["gem", "build", "ifcnext.gemspec"], cwd=st)
        gem = st / f"ifcnext-{ver}.gem"
        shutil.copy(gem, out / gem.name)
    return [out / f"ifcnext-{ver}.gem"]


# ------------------------------------------------------------------ php

def build_php(natives: Path, out: Path, ver: str) -> list[Path]:
    dest = out / f"ifcnext-php-{ver}.zip"
    composer = {
        "name": "ifcnext/ifcnext",
        "description": SUMMARY,
        "type": "library",
        "license": LICENSE,
        "version": ver,
        "homepage": REPO_URL,
        "require": {"php": ">=8.1", "ext-ffi": "*"},
        "autoload": {"files": ["Ifcnext.php"]},
    }
    usage = "require 'vendor/autoload.php';   // or require 'Ifcnext.php';\n$m = Ifcnext\\Model::open('model.ifc');\necho $m->count(types: ['IfcWall']);"
    with zipfile.ZipFile(dest, "w", zipfile.ZIP_DEFLATED) as z:
        z.write(B / "php" / "Ifcnext.php", "Ifcnext.php")
        z.writestr("composer.json", json.dumps(composer, indent=2) + "\n")
        z.writestr("README.md", readme("PHP", "composer require ifcnext/ifcnext   (needs ffi.enable=1)", usage))
        for p in license_files():
            z.write(p, p.name)
        for r in rids_with_musl(natives):
            z.write(shared_lib(natives, r), f"native/{r}/{shared_lib(natives, r).name}")
    return [dest]


# ------------------------------------------------------------------ c / c++

def build_c(natives: Path, out: Path, ver: str) -> list[Path]:
    made = []
    for r in rids(natives):
        dest = out / f"ifcnext-c-{ver}-{r}.zip"
        with zipfile.ZipFile(dest, "w", zipfile.ZIP_DEFLATED) as z:
            z.write(ROOT / "crates" / "ifcnext-ffi" / "include" / "ifcnext.h", "include/ifcnext.h")
            z.write(B / "cpp" / "ifcnext.hpp", "include/ifcnext.hpp")
            for f in sorted((natives / r).iterdir()):
                if f.is_file():
                    z.write(f, f"lib/{f.name}")
            for p in license_files():
                z.write(p, p.name)
            z.writestr("README.md", readme("C and C++", f"unzip ifcnext-c-{ver}-{r}.zip", "cc -I include app.c -L lib -lifcnext      # MSVC: cl /I include app.c lib\\ifcnext.dll.lib"))
        made.append(dest)
    return made


# The command line binaries: <cli dir>/<rid>/ifcnext(.exe), set by --cli (kept apart from the
# natives, whose folders go whole into the C archives).
CLI_DIR: Path | None = None
CLI_README = """# ifcnext command line

{summary}. One self-contained executable: no runtime, no other file needed.

```
ifcnext info model.ifc
ifcnext elements model.ifc -t IfcWall -s name,storey,Qto_WallBaseQuantities.Length
ifcnext convert model.ifc model.glb
ifcnext mcp --root ./models        # MCP server for AI agents
ifcnext serve --root ./models      # HTTP API
```

Put `{exe}` on your PATH. The install scripts do it for you:

```
curl -fsSL https://raw.githubusercontent.com/chuongmep/ifc-next/main/install.sh | sh     # Linux, macOS
irm https://raw.githubusercontent.com/chuongmep/ifc-next/main/install.ps1 | iex          # Windows
```

Documentation: {docs}/docs/cli.html

License: {license} (COPYING.LESSER and COPYING). The licenses of the third-party
code in the executable are in THIRD-PARTY-LICENSES.txt.
"""


def build_cli(natives: Path, out: Path, ver: str) -> list[Path]:
    """ifcnext-cli-<ver>-<rid>.zip (Windows) or .tar.gz (Linux, macOS: keeps the exec bit),
    flat: the executable, the licenses and a README."""
    if CLI_DIR is None:
        print("  no --cli folder: skipped")
        return []
    made = []
    for r in sorted(d.name for d in CLI_DIR.iterdir() if d.is_dir()):
        win = r.startswith("win")
        exe = CLI_DIR / r / ("ifcnext.exe" if win else "ifcnext")
        if not exe.is_file():
            sys.exit(f"cli: no {exe.name} in {CLI_DIR / r}")
        readme_text = CLI_README.format(summary=SUMMARY, exe=exe.name, docs=DOCS_URL, license=LICENSE).encode()
        files = [(exe.name, exe.read_bytes(), 0o755), ("README.md", readme_text, 0o644)]
        files += [(p.name, p.read_bytes(), 0o644) for p in license_files()]
        if win:
            dest = out / f"ifcnext-cli-{ver}-{r}.zip"
            with zipfile.ZipFile(dest, "w", zipfile.ZIP_DEFLATED) as z:
                for name, data, _ in files:
                    z.writestr(zipfile.ZipInfo(name, date_time=(2026, 1, 1, 0, 0, 0)), data, zipfile.ZIP_DEFLATED)
        else:
            dest = out / f"ifcnext-cli-{ver}-{r}.tar.gz"
            with tarfile.open(dest, "w:gz") as t:
                for name, data, mode in files:
                    info = tarfile.TarInfo(name)
                    info.size, info.mode, info.mtime = len(data), mode, 1767225600
                    t.addfile(info, io.BytesIO(data))
        made.append(dest)
    return made


BUILDERS = {
    "python": (build_python, None),
    "npm": (build_npm, "npm"),
    "nuget": (build_nuget, "dotnet"),
    "maven": (build_maven, "javac"),
    "gem": (build_gem, "gem"),
    "php": (build_php, None),
    "c": (build_c, None),
    "cli": (build_cli, None),
}


def natives_from_target() -> Path:
    """This machine's target/release as a one-platform natives folder."""
    osn = "win" if os.name == "nt" else "osx" if sys.platform == "darwin" else "linux"
    arch = "arm64" if platform.machine().lower() in ("arm64", "aarch64") else "x64"
    rid = f"{osn}-{arch}"
    tgt = ROOT / "target" / "release"
    d = Path(tempfile.mkdtemp(prefix="ifcnext-natives-")) / rid
    d.mkdir(parents=True)
    names = {"win": ["ifcnext.dll", "ifcnext.dll.lib", "ifcnext.lib"], "linux": ["libifcnext.so", "libifcnext.a"], "osx": ["libifcnext.dylib", "libifcnext.a"]}[osn]
    for n in names:
        if (tgt / n).is_file():
            shutil.copy(tgt / n, d / n)
    return d.parent


def cli_from_target() -> Path | None:
    """This machine's target/release/ifcnext(.exe) as a one-platform cli folder."""
    exe = ROOT / "target" / "release" / ("ifcnext.exe" if os.name == "nt" else "ifcnext")
    if not exe.is_file():
        return None
    rid = next(iter(natives_from_target().iterdir())).name
    d = Path(tempfile.mkdtemp(prefix="ifcnext-cli-")) / rid
    d.mkdir(parents=True)
    shutil.copy(exe, d / exe.name)
    return d.parent


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--natives", type=Path)
    ap.add_argument("--natives-from-target", action="store_true", help="use target/release (this platform only)")
    ap.add_argument("--out", type=Path, default=ROOT / "dist")
    ap.add_argument("--only", default="", help="comma-separated: " + ",".join(BUILDERS))
    ap.add_argument("--strict", action="store_true", help="fail when a package's tool is missing")
    ap.add_argument("--cli", type=Path, help="command line executables: DIR/<rid>/ifcnext(.exe)")
    a = ap.parse_args()
    global CLI_DIR
    CLI_DIR = a.cli.resolve() if a.cli else (cli_from_target() if a.natives_from_target else None)
    natives = natives_from_target() if a.natives_from_target else a.natives
    if natives is None:
        sys.exit("give --natives DIR or --natives-from-target")
    natives = natives.resolve()
    out = a.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    ver = version()
    only = [x for x in a.only.split(",") if x] or list(BUILDERS)
    print(f"ifcnext {ver}: platforms {', '.join(rids(natives))}")
    done, skipped = [], []
    for name in only:
        fn, needs = BUILDERS[name]
        if needs and not tool(needs):
            if a.strict:
                sys.exit(f"{name}: '{needs}' not found")
            skipped.append(f"{name} (no {needs})")
            continue
        print(f"== {name}")
        done += fn(natives, out, ver)
    print("\nbuilt:")
    for p in done:
        print(f"  {p.relative_to(out) if p.is_relative_to(out) else p}  {p.stat().st_size / 1e6:.1f} MB")
    if skipped:
        print("skipped: " + ", ".join(skipped))


if __name__ == "__main__":
    main()
