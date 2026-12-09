"""Unit tests for packaging/build.py and packaging/version.py. Standard library only, no
toolchains and no real native library: fake libraries stand in for the CI natives.

    python -m unittest discover -s packaging/tests -v
"""
import base64
import hashlib
import json
import shutil
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "packaging"))
import build  # noqa: E402
import maven_bundle  # noqa: E402
import version  # noqa: E402

LIBS = {"win-x64": ["ifcnext.dll", "ifcnext.dll.lib", "ifcnext.lib"], "linux-arm64": ["libifcnext.so", "libifcnext.a"], "osx-arm64": ["libifcnext.dylib", "libifcnext.a"]}


class Fixture(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="ifcnext-pkg-test-"))
        self.natives = self.tmp / "natives"
        for rid, names in LIBS.items():
            (self.natives / rid).mkdir(parents=True)
            for n in names:
                (self.natives / rid / n).write_bytes(f"fake {rid} {n}".encode())
        self.out = self.tmp / "dist"
        self.out.mkdir()

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)


class Natives(Fixture):
    def test_rids_found(self):
        self.assertEqual(sorted(build.rids(self.natives)), sorted(LIBS))

    def test_no_natives_is_an_error(self):
        empty = self.tmp / "empty"
        empty.mkdir()
        with self.assertRaises(SystemExit):
            build.rids(empty)

    def test_every_rid_has_a_wheel_tag(self):
        for rid in ["win-x64", "win-arm64", "linux-x64", "linux-arm64", "osx-x64", "osx-arm64"]:
            self.assertIn(rid, build.WHEEL_TAG)
        self.assertTrue(build.WHEEL_TAG["linux-x64"].startswith("manylinux_2_17_x86_64"))


class Wheel(Fixture):
    def test_wheel_is_valid(self):
        whl = build.wheel(self.natives, self.out, "linux-arm64", "1.2.3")
        self.assertEqual(whl.name, "ifcnext-1.2.3-py3-none-manylinux_2_17_aarch64.manylinux2014_aarch64.whl")
        with zipfile.ZipFile(whl) as z:
            names = set(z.namelist())
            self.assertIn("ifcnext/__init__.py", names)
            self.assertIn("ifcnext/py.typed", names)  # PEP 561 marker: IDEs and type checkers use the hints
            self.assertIn("ifcnext/native/linux-arm64/libifcnext.so", names)
            self.assertNotIn("ifcnext/native/linux-arm64/libifcnext.a", names, "static library must not be in the wheel")
            meta = z.read("ifcnext-1.2.3.dist-info/METADATA").decode()
            self.assertIn("Name: ifcnext\nVersion: 1.2.3\n", meta)
            wheel_txt = z.read("ifcnext-1.2.3.dist-info/WHEEL").decode()
            self.assertIn("Root-Is-Purelib: false", wheel_txt)
            self.assertIn("Tag: py3-none-manylinux_2_17_aarch64", wheel_txt)
            # RECORD lists every file with a correct hash and size
            record = z.read("ifcnext-1.2.3.dist-info/RECORD").decode().splitlines()
            listed = {}
            for line in record:
                path, digest, size = line.rsplit(",", 2)
                listed[path] = (digest, size)
            self.assertEqual(set(listed), names)
            for path, (digest, size) in listed.items():
                if path.endswith("RECORD"):
                    self.assertEqual((digest, size), ("", ""))
                    continue
                data = z.read(path)
                want = "sha256=" + base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=").decode()
                self.assertEqual(digest, want, path)
                self.assertEqual(int(size), len(data), path)

    def test_wheel_is_reproducible(self):
        a = build.wheel(self.natives, self.out, "win-x64", "1.0.0").read_bytes()
        b = build.wheel(self.natives, self.out, "win-x64", "1.0.0").read_bytes()
        self.assertEqual(a, b)

    def test_one_wheel_per_platform(self):
        made = build.build_python(self.natives, self.out, "1.0.0")
        self.assertEqual(len(made), len(LIBS))


class Archives(Fixture):
    def test_c_archive(self):
        made = build.build_c(self.natives, self.out, "1.0.0")
        self.assertEqual(len(made), len(LIBS))
        with zipfile.ZipFile(self.out / "ifcnext-c-1.0.0-win-x64.zip") as z:
            names = set(z.namelist())
        self.assertTrue({"include/ifcnext.h", "include/ifcnext.hpp", "lib/ifcnext.dll", "lib/ifcnext.dll.lib", "README.md"} <= names)

    def test_php_package(self):
        [z_path] = build.build_php(self.natives, self.out, "1.0.0")
        with zipfile.ZipFile(z_path) as z:
            composer = json.loads(z.read("composer.json"))
            names = set(z.namelist())
        self.assertEqual(composer["name"], "ifcnext/ifcnext")
        self.assertEqual(composer["version"], "1.0.0")
        self.assertIn("ext-ffi", composer["require"])
        self.assertIn("Ifcnext.php", names)
        for rid in LIBS:
            self.assertIn(f"native/{rid}/{build.SHARED[rid.split('-')[0]]}", names)


class Version(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp(prefix="ifcnext-ver-test-"))
        (self.root / "crates" / "a").mkdir(parents=True)
        (self.root / "bindings" / "node").mkdir(parents=True)
        (self.root / "Cargo.toml").write_text('[workspace]\nmembers = ["crates/a"]\n\n[workspace.package]\nversion = "0.1.0"\nedition = "2021"\n\n[profile.release]\nopt-level = 3\n')
        (self.root / "crates" / "a" / "Cargo.toml").write_text('[package]\nname = "a"\nversion.workspace = true\n')
        (self.root / "Cargo.lock").write_text('version = 4\n\n[[package]]\nname = "a"\nversion = "0.1.0"\n\n[[package]]\nname = "memchr"\nversion = "2.7.4"\n')
        (self.root / "bindings" / "node" / "package.json").write_text(json.dumps({"name": "ifcnext", "version": "0.1.0"}))
        (self.root / "bindings" / "node" / "package-lock.json").write_text(json.dumps({"version": "0.1.0", "packages": {"": {"version": "0.1.0"}}}))

    def tearDown(self):
        shutil.rmtree(self.root, ignore_errors=True)

    def test_consistent(self):
        self.assertEqual(version.check(self.root), [])
        self.assertEqual(version.check(self.root, tag="v0.1.0"), [])
        self.assertEqual(version.check(self.root, tag="refs/tags/v0.1.0"), [])

    def test_tag_mismatch(self):
        problems = version.check(self.root, tag="v0.2.0")
        self.assertEqual(len(problems), 1)
        self.assertIn("does not match", problems[0])

    def test_drift_detected(self):
        (self.root / "bindings" / "node" / "package.json").write_text(json.dumps({"version": "0.0.9"}))
        self.assertTrue(any("package.json" in p for p in version.check(self.root)))

    def test_set_updates_everything_but_dependencies(self):
        version.set_version("1.4.0", self.root)
        self.assertEqual(set(version.read_all(self.root).values()), {"1.4.0"})
        lock = (self.root / "Cargo.lock").read_text()
        self.assertIn('name = "memchr"\nversion = "2.7.4"', lock)
        self.assertIn("[profile.release]", (self.root / "Cargo.toml").read_text())

    def test_set_rejects_non_semver(self):
        with self.assertRaises(SystemExit):
            version.set_version("1.4", self.root)

    def test_build_reads_the_same_version(self):
        self.assertEqual(build.version(), version.read_all()["Cargo.toml"])


class MavenBundle(Fixture):
    def make(self, art="ifcnext", ver="1.0.0"):
        for k in maven_bundle.KINDS:
            (self.out / f"{art}-{ver}{k}").write_bytes(b"x" if k != ".pom" else build.pom(art, ver, "jar", "").encode())

    def test_pom_has_what_central_requires(self):
        pom = build.pom("ifcnext", "1.0.0", "jar", "")
        for tag in ("<groupId>io.github.chuongmep</groupId>", "<name>", "<description>", "<url>", "<licenses>", "<developers>", "<scm>"):
            self.assertIn(tag, pom)

    def test_unsigned_bundle_layout(self):
        self.make()
        self.make("ifcnext-kotlin")
        out = self.tmp / "bundle.zip"
        maven_bundle.bundle(self.out, out, signed=False)
        with zipfile.ZipFile(out) as z:
            names = set(z.namelist())
            prefix = "io/github/chuongmep/ifcnext/1.0.0/"
            self.assertIn(prefix + "ifcnext-1.0.0.jar", names)
            self.assertIn(prefix + "ifcnext-1.0.0-sources.jar.sha1", names)
            self.assertIn("io/github/chuongmep/ifcnext-kotlin/1.0.0/ifcnext-kotlin-1.0.0.pom.md5", names)
            self.assertEqual(z.read(prefix + "ifcnext-1.0.0.jar.sha1").decode(), hashlib.sha1(b"x").hexdigest())
        self.assertEqual(len(names), 2 * 4 * 3)

    def test_missing_part_is_an_error(self):
        self.make()
        (self.out / "ifcnext-1.0.0-javadoc.jar").unlink()
        with self.assertRaises(SystemExit):
            maven_bundle.artifacts(self.out)


if __name__ == "__main__":
    unittest.main()
