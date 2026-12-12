#!/usr/bin/env python3
"""Install each built package the way a user would, in a clean temporary project, run the
documented example (bindings/<lang>/example.*) and compare its output with the expected
output. Nothing from bindings/ is on the path and IFCNEXT_LIB is unset, so the library
must come from the package itself.

    python packaging/test_packages.py --dist dist [--only python,npm,...]

Prints a table; exits 1 if any package FAILs. A missing package or toolchain is SKIPPED.
"""
from __future__ import annotations

import argparse
import glob
import os
import platform
import shutil
import subprocess
import sys
import tarfile
import tempfile
import venv
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
B = ROOT / "bindings"
FIXTURE = ROOT / "crates" / "ifcnext-core" / "tests" / "data" / "wall_opening.ifc"
WIN = os.name == "nt"


def rid() -> str:
    osn = "win" if WIN else "osx" if sys.platform == "darwin" else "linux"
    return f"{osn}-{'arm64' if platform.machine().lower() in ('arm64', 'aarch64') else 'x64'}"


def expected(lang: str) -> list[str]:
    if lang == "cli":  # t_cli checks the output itself
        return ["cli ok"]
    f = B / lang / "example.out"
    if not f.exists():
        f = B / "example_output.txt"
    return [l.rstrip() for l in f.read_text().splitlines() if l.strip()]


def env() -> dict:
    e = dict(os.environ)
    e.pop("IFCNEXT_LIB", None)
    return e


def sh(cmd, cwd: Path, extra_env: dict | None = None) -> tuple[int, str]:
    e = env()
    e.update(extra_env or {})
    r = subprocess.run([str(c) for c in cmd], cwd=cwd, env=e, capture_output=True, text=True, encoding="utf-8", errors="replace",
                       shell=WIN and Path(str(cmd[0])).suffix == "" and str(cmd[0]) in ("npm", "gem", "composer", "kotlinc"))
    return r.returncode, (r.stdout or "") + (r.stderr or "")


def must(cmd, cwd: Path, extra_env: dict | None = None) -> str:
    code, out = sh(cmd, cwd, extra_env)
    if code != 0:
        raise RuntimeError(f"{' '.join(map(str, cmd))} failed ({code}):\n{out}")
    return out


def compare(lang: str, out: str) -> tuple[bool, str]:
    want = expected(lang)
    got = [l.rstrip() for l in out.splitlines() if l.strip()]
    tail = got[-len(want):] if len(got) >= len(want) else got
    if tail == want:
        return True, ""
    return False, "expected:\n  " + "\n  ".join(want) + "\nactual:\n  " + "\n  ".join(got)


def one(dist: Path, pattern: str) -> Path | None:
    # never the -sources / -javadoc jars that sit next to the Maven jars
    m = sorted(p for p in glob.glob(str(dist / pattern)) if not p.endswith(("-sources.jar", "-javadoc.jar")))
    return Path(m[-1]) if m else None


# ------------------------------------------------------------------ languages

def t_python(dist: Path, tmp: Path):
    tag = {"win-x64": "win_amd64", "win-arm64": "win_arm64", "linux-x64": "manylinux*x86_64", "linux-arm64": "manylinux*aarch64",
           "osx-x64": "macosx*x86_64", "osx-arm64": "macosx*arm64"}[rid()]
    whl = one(dist, f"ifcnext-*-py3-none-*{tag}*.whl")
    if not whl:
        return None, f"no wheel for {rid()}"
    venv.create(tmp / "venv", with_pip=True)
    py = tmp / "venv" / ("Scripts/python.exe" if WIN else "bin/python")
    must([py, "-m", "pip", "install", "-q", "--no-index", whl], tmp)
    shutil.copy(B / "python" / "example.py", tmp / "app.py")
    code, out = sh([py, "-I", "app.py", FIXTURE], tmp)   # -I: only the installed package
    return code, out


def t_npm(dist: Path, tmp: Path, runtime: str = "node"):
    tgz = one(dist, "ifcnext-*.tgz")
    if not tgz:
        return None, "no npm package"
    if not shutil.which(runtime):
        return None, f"no {runtime}"
    (tmp / "package.json").write_text('{"name":"app","version":"1.0.0","private":true}\n')
    must(["npm", "install", "--no-audit", "--no-fund", "--silent", str(tgz)], tmp)
    shutil.copy(B / "node" / "example.js", tmp / "app.js")
    return sh([shutil.which(runtime), "app.js", FIXTURE], tmp)


def t_bun(dist: Path, tmp: Path):
    return t_npm(dist, tmp, "bun")


def t_nuget(dist: Path, tmp: Path):
    nupkg = one(dist, "Ifcnext.*.nupkg")
    if not nupkg:
        return None, "no NuGet package"
    if not shutil.which("dotnet"):
        return None, "no dotnet"
    ver = nupkg.name[len("Ifcnext."):-len(".nupkg")]
    with zipfile.ZipFile(nupkg) as z:   # API docs for IntelliSense
        if "lib/net8.0/Ifcnext.xml" not in z.namelist():
            raise RuntimeError("lib/net8.0/Ifcnext.xml (XML docs for IntelliSense) missing from the package")
    (tmp / "nuget.config").write_text(f"""<?xml version="1.0" encoding="utf-8"?>
<configuration><packageSources><clear /><add key="local" value="{dist}" /><add key="nuget.org" value="https://api.nuget.org/v3/index.json" /></packageSources></configuration>
""")
    (tmp / "App.csproj").write_text(f"""<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup><OutputType>Exe</OutputType><TargetFramework>net8.0</TargetFramework><RollForward>Major</RollForward><Nullable>enable</Nullable><ImplicitUsings>disable</ImplicitUsings></PropertyGroup>
  <ItemGroup><PackageReference Include="Ifcnext" Version="{ver}" /></ItemGroup>
</Project>
""")
    shutil.copy(B / "dotnet" / "Example" / "Program.cs", tmp / "Program.cs")
    nugets = tmp / "nuget-cache"   # fresh cache: never a stale copy of the same version
    must(["dotnet", "build", "-nologo", "-v", "q", "-o", "out"], tmp, {"NUGET_PACKAGES": str(nugets)})
    return sh(["dotnet", tmp / "out" / "App.dll", FIXTURE], tmp)


def t_maven(dist: Path, tmp: Path):
    jar = one(dist, "ifcnext-[0-9]*.jar")
    if not jar:
        return None, "no jar"
    if not (shutil.which("javac") and shutil.which("java")):
        return None, "no JDK"
    shutil.copy(B / "java" / "src" / "Example.java", tmp / "Example.java")
    must(["javac", "-cp", jar, "-d", tmp, tmp / "Example.java"], tmp)
    return sh(["java", "--enable-native-access=ALL-UNNAMED", "-cp", f"{jar}{os.pathsep}{tmp}", "Example", FIXTURE], tmp)


def t_kotlin(dist: Path, tmp: Path):
    jar, kjar = one(dist, "ifcnext-[0-9]*.jar"), one(dist, "ifcnext-kotlin-*.jar")
    if not (jar and kjar):
        return None, "no Kotlin jar"
    if not shutil.which("kotlinc"):
        return None, "no kotlinc"
    shutil.copy(B / "kotlin" / "src" / "Example.kt", tmp / "Example.kt")
    cp = f"{jar}{os.pathsep}{kjar}"
    # kotlinc is a .bat on Windows: cmd would split the classpath at ';', so pass it in an @argfile
    (tmp / "kotlinc.args").write_text(f'-cp "{cp}"\n'.replace("\\", "/"), encoding="utf-8")
    must(["kotlinc", "@kotlinc.args", "Example.kt", "-include-runtime", "-d", "app.jar"], tmp)
    return sh(["java", "--enable-native-access=ALL-UNNAMED", "-cp", f"app.jar{os.pathsep}{cp}", "ExampleKt", FIXTURE], tmp)


def t_gem(dist: Path, tmp: Path):
    gem = one(dist, "ifcnext-*.gem")
    if not gem:
        return None, "no gem"
    if not shutil.which("gem"):
        return None, "no ruby"
    home = tmp / "gems"
    must(["gem", "install", "--local", "--no-document", "--install-dir", home, gem], tmp)
    shutil.copy(B / "ruby" / "example.rb", tmp / "app.rb")
    return sh(["ruby", "app.rb", FIXTURE], tmp, {"GEM_HOME": str(home), "GEM_PATH": str(home)})


def t_php(dist: Path, tmp: Path):
    z = one(dist, "ifcnext-php-*.zip")
    if not z:
        return None, "no PHP package"
    if not shutil.which("php"):
        return None, "no php"
    zipfile.ZipFile(z).extractall(tmp / "pkg")
    shutil.copy(B / "php" / "example.php", tmp / "pkg" / "example.php")
    return sh(["php", "-d", "ffi.enable=1", "example.php", FIXTURE], tmp / "pkg")


def t_c(dist: Path, tmp: Path, lang: str = "c"):
    z = one(dist, f"ifcnext-c-*-{rid()}.zip")
    if not z:
        return None, f"no C archive for {rid()}"
    zipfile.ZipFile(z).extractall(tmp)
    src = B / lang / ("example.c" if lang == "c" else "example.cpp")
    exe = tmp / ("app.exe" if WIN else "app")
    if WIN:
        if not shutil.which("cl"):
            return None, "no MSVC cl on PATH (run from a developer prompt)"
        flags = ["/EHsc", "/std:c++17"] if lang == "cpp" else []
        must(["cl", "/nologo", *flags, "/I", tmp / "include", src, tmp / "lib" / "ifcnext.dll.lib", f"/Fe:{exe}"], tmp)
        shutil.copy(tmp / "lib" / "ifcnext.dll", tmp)
        return sh([exe, FIXTURE], tmp)
    cc = "c++" if lang == "cpp" else "cc"
    if not shutil.which(cc):
        return None, f"no {cc}"
    std = ["-std=c++17"] if lang == "cpp" else []
    rpath = "-Wl,-rpath," + str(tmp / "lib")
    must([cc, *std, "-I", tmp / "include", src, "-L", tmp / "lib", "-lifcnext", rpath, "-o", exe], tmp)
    return sh([exe, FIXTURE], tmp)


def t_cpp(dist: Path, tmp: Path):
    return t_c(dist, tmp, "cpp")


def t_cli(dist: Path, tmp: Path):
    """The command line archive of this platform: unpacked on its own, it runs."""
    a = one(dist, f"ifcnext-cli-*-{rid()}.zip" if WIN else f"ifcnext-cli-*-{rid()}.tar.gz")
    if not a:
        return None, f"no command line archive for {rid()}"
    ver = a.name.removeprefix("ifcnext-cli-").removesuffix(f"-{rid()}.zip").removesuffix(f"-{rid()}.tar.gz")
    if WIN:
        zipfile.ZipFile(a).extractall(tmp)
    else:
        with tarfile.open(a) as t:
            t.extractall(tmp, filter="tar") if hasattr(tarfile, "data_filter") else t.extractall(tmp)
    exe = tmp / ("ifcnext.exe" if WIN else "ifcnext")
    if not WIN and not os.access(exe, os.X_OK):
        return 1, f"{exe.name} in {a.name} is not executable"
    v = must([exe, "--version"], tmp).strip()
    if v != f"ifcnext {ver}":
        return 1, f"--version printed {v!r}, expected 'ifcnext {ver}'"
    info = must([exe, "info", FIXTURE], tmp)
    if "IFC4" not in info:
        return 1, info
    missing = [n for n in ("COPYING", "COPYING.LESSER", "THIRD-PARTY-LICENSES.txt", "README.md") if not (tmp / n).is_file()]
    if missing:
        return 1, f"missing in {a.name}: {missing}"
    return 0, "cli ok"


TESTS = {
    "python": ("python", t_python), "node": ("node", t_npm), "bun": ("node", t_bun), "nuget": ("dotnet", t_nuget),
    "java": ("java", t_maven), "kotlin": ("kotlin", t_kotlin), "ruby": ("ruby", t_gem), "php": ("php", t_php),
    "c": ("c", t_c), "cpp": ("cpp", t_cpp), "cli": ("cli", t_cli),
}


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist")
    ap.add_argument("--only", default="")
    ap.add_argument("--require", default="", help="comma-separated tests that must not be SKIPPED")
    a = ap.parse_args()
    dist = a.dist.resolve()
    only = [x for x in a.only.split(",") if x] or list(TESTS)
    required = {x for x in a.require.split(",") if x}
    results = {}
    for name in only:
        lang, fn = TESTS[name]
        print(f"== {name}", flush=True)
        with tempfile.TemporaryDirectory(prefix=f"ifcnext-pkg-{name}-") as t:
            try:
                code, out = fn(dist, Path(t))
            except Exception as e:  # a failed install or build is a FAIL, with its output
                code, out = 1, str(e)
            if code is None:
                results[name] = f"SKIPPED ({out})"
                if name in required:
                    results[name] = f"FAIL (required, but skipped: {out})"
                continue
            ok, diff = compare(lang, out)
            if code == 0 and ok:
                results[name] = "PASS"
            else:
                results[name] = f"FAIL (exit {code})"
                print(out if not diff else diff)
        print(f"-> {results[name]}", flush=True)
    print(f"\n| Package ({rid()}) | Result |\n|---|---|")
    for k, v in results.items():
        print(f"| {k} | {v} |")
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a", encoding="utf-8") as f:
            f.write(f"### Packages on {rid()}\n\n| Package | Result |\n|---|---|\n" + "".join(f"| {k} | {v} |\n" for k, v in results.items()))
    sys.exit(1 if any(v.startswith("FAIL") for v in results.values()) else 0)


if __name__ == "__main__":
    main()
