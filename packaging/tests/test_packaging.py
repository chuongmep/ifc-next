"""Unit tests for packaging/build.py and packaging/version.py. Standard library only, no
toolchains and no real native library: fake libraries stand in for the CI natives.

    python -m unittest discover -s packaging/tests -v
"""
import base64
import hashlib
import json
import shutil
import sys
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "packaging"))
import build  # noqa: E402
import maven_bundle  # noqa: E402
import publish_crates  # noqa: E402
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

    def test_wheel_carries_the_licenses(self):
        whl = build.wheel(self.natives, self.out, "win-x64", "1.2.3")
        with zipfile.ZipFile(whl) as z:
            meta = z.read("ifcnext-1.2.3.dist-info/METADATA").decode()
            for name in build.LICENSE_FILES:  # PEP 639
                self.assertIn(f"License-File: {name}\n", meta)
                self.assertEqual(z.read(f"ifcnext-1.2.3.dist-info/licenses/{name}"), (ROOT / name).read_bytes())
        self.assertIn("Metadata-Version: 2.4\n", meta)
        self.assertIn("License-Expression: LGPL-3.0-or-later\n", meta)
        self.assertNotIn("Classifier: License ::", meta, "PEP 639: the expression replaces license classifiers")
        self.assertNotIn("ifcopenshell", meta.lower(), "independent implementation: not an IfcOpenShell keyword")
        self.assertIn("Project-URL: Homepage, https://github.com/chuongmep/ifc-next\n", meta)
        self.assertNotIn("Home-page:", meta)  # deprecated: Project-URL replaces it (PEP 753)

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
        self.assertTrue(set(build.LICENSE_FILES) <= names, "license files at the top level")

    def test_cli_archives(self):
        cli = self.tmp / "cli"
        for rid, exe in [("win-x64", "ifcnext.exe"), ("linux-arm64", "ifcnext"), ("osx-arm64", "ifcnext")]:
            (cli / rid).mkdir(parents=True)
            (cli / rid / exe).write_bytes(f"fake {rid}".encode())
        old, build.CLI_DIR = build.CLI_DIR, cli
        try:
            made = build.build_cli(self.natives, self.out, "1.0.0")
        finally:
            build.CLI_DIR = old
        self.assertEqual(sorted(p.name for p in made), ["ifcnext-cli-1.0.0-linux-arm64.tar.gz", "ifcnext-cli-1.0.0-osx-arm64.tar.gz", "ifcnext-cli-1.0.0-win-x64.zip"])
        with zipfile.ZipFile(self.out / "ifcnext-cli-1.0.0-win-x64.zip") as z:
            self.assertEqual(set(z.namelist()), {"ifcnext.exe", "README.md", *build.LICENSE_FILES})
            self.assertEqual(z.read("ifcnext.exe"), b"fake win-x64")
        with tarfile.open(self.out / "ifcnext-cli-1.0.0-linux-arm64.tar.gz") as t:
            self.assertEqual(set(t.getnames()), {"ifcnext", "README.md", *build.LICENSE_FILES})
            self.assertEqual(t.getmember("ifcnext").mode & 0o777, 0o755, "the executable keeps its exec bit")
            self.assertNotIn(b"natives", t.extractfile("README.md").read())

    def test_cli_without_folder_is_skipped(self):
        old, build.CLI_DIR = build.CLI_DIR, None
        try:
            self.assertEqual(build.build_cli(self.natives, self.out, "1.0.0"), [])
        finally:
            build.CLI_DIR = old

    def test_php_package_carries_the_licenses(self):
        [z_path] = build.build_php(self.natives, self.out, "1.0.0")
        with zipfile.ZipFile(z_path) as z:
            for name in build.LICENSE_FILES:
                self.assertEqual(z.read(name), (ROOT / name).read_bytes())

    def test_jars_carry_the_licenses(self):
        classes = self.tmp / "classes"
        (classes / "dev" / "ifcnext").mkdir(parents=True)
        (classes / "dev" / "ifcnext" / "Ifcnext.class").write_bytes(b"x")
        made = build.maven_artifact(self.out, "ifcnext", "1.0.0", classes, {"dev/ifcnext/Ifcnext.java": b"x"}, None, "", "Manifest-Version: 1.0\n")
        jars = [p for p in made if p.suffix == ".jar"]
        self.assertEqual(len(jars), 3)
        for jar in jars:
            with zipfile.ZipFile(jar) as z:
                for name in build.LICENSE_FILES:
                    self.assertEqual(z.read(f"META-INF/{name}"), (ROOT / name).read_bytes(), jar.name)

    @unittest.skipUnless(shutil.which("npm"), "npm not found")
    def test_npm_package_carries_the_licenses(self):
        import tarfile
        [tgz] = build.build_npm(self.natives, self.out, "1.0.0")
        with tarfile.open(tgz) as t:
            names = set(t.getnames())
        for name in build.LICENSE_FILES:
            self.assertIn(f"package/{name}", names)
        with tarfile.open(tgz) as t:
            pkg = json.load(t.extractfile("package/package.json"))
        self.assertEqual((tgz.name, pkg["name"]), ("ifcnext-1.0.0.tgz", "@chuongmep/ifcnext"))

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


class Copies(unittest.TestCase):
    """Files kept twice because a package cannot reach outside its folder: the Go module
    (bindings/go) and every crate published to crates.io are published from their own
    directories."""

    def test_go_module_header_is_the_ffi_header(self):
        self.assertEqual((ROOT / "bindings" / "go" / "ifcnext.h").read_bytes(),
                         (ROOT / "crates" / "ifcnext-ffi" / "include" / "ifcnext.h").read_bytes(),
                         "copy crates/ifcnext-ffi/include/ifcnext.h to bindings/go/ifcnext.h")

    def test_license_copies(self):
        crates = [t.parent.relative_to(ROOT).as_posix() for t in sorted((ROOT / "crates").glob("*/Cargo.toml"))
                  if "\npublish = false" not in t.read_text(encoding="utf-8")]
        self.assertIn("crates/ifcnext", crates)
        for d in ("bindings/go", *crates):
            for name in ("COPYING", "COPYING.LESSER"):
                self.assertEqual((ROOT / d / name).read_bytes(), (ROOT / name).read_bytes(), f"copy {name} to {d}/")

    def test_go_module_builds_from_its_own_folder(self):
        src = (ROOT / "bindings" / "go" / "ifcnext.go").read_text(encoding="utf-8")
        self.assertIn("#cgo CFLAGS: -I${SRCDIR}\n", src)
        self.assertNotIn("${SRCDIR}/..", src, "go get users only have the module folder")


class Repository(unittest.TestCase):
    def test_repository_url(self):
        self.assertEqual(build.REPO_URL, "https://github.com/chuongmep/ifc-next")
        for p in [*(ROOT / "packaging").rglob("*.py"), *(ROOT / ".github").rglob("*.yml")]:
            if p.resolve() != Path(__file__).resolve():
                self.assertNotIn("ifc-open-" + "next", p.read_text(encoding="utf-8"), p)


class Version(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp(prefix="ifcnext-ver-test-"))
        (self.root / "crates" / "a").mkdir(parents=True)
        (self.root / "bindings" / "node").mkdir(parents=True)
        (self.root / "Cargo.toml").write_text('[workspace]\nmembers = ["crates/a"]\n\n[workspace.package]\nversion = "0.1.0"\nedition = "2021"\n\n'
                                              '[workspace.dependencies]\nifcnext = { package = "ifcnext-core", path = "crates/core", version = "0.1.0" }\nserde = "1.0.0"\n\n'
                                              '[profile.release]\nopt-level = 3\n')
        (self.root / "crates" / "a" / "Cargo.toml").write_text('[package]\nname = "a"\nversion.workspace = true\n\n[dependencies]\n'
                                                               'ifcnext-write = { path = "../w", version = "0.1.0", optional = true }\nmemchr = { version = "2.7.4" }\n')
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

    def test_dependency_drift_detected(self):
        toml = self.root / "crates" / "a" / "Cargo.toml"
        toml.write_text(toml.read_text().replace('version = "0.1.0"', 'version = "0.0.9"'))
        self.assertTrue(any("dependency ifcnext-write" in p for p in version.check(self.root)))

    def test_drift_detected(self):
        (self.root / "bindings" / "node" / "package.json").write_text(json.dumps({"version": "0.0.9"}))
        self.assertTrue(any("package.json" in p for p in version.check(self.root)))

    def test_set_updates_everything_but_dependencies(self):
        version.set_version("1.4.0", self.root)
        self.assertEqual(set(version.read_all(self.root).values()), {"1.4.0"})
        lock = (self.root / "Cargo.lock").read_text()
        self.assertIn('name = "memchr"\nversion = "2.7.4"', lock)
        crate = (self.root / "crates" / "a" / "Cargo.toml").read_text()
        self.assertIn('version = "1.4.0", optional = true', crate)
        self.assertIn('memchr = { version = "2.7.4" }', crate)
        self.assertIn('serde = "1.0.0"', (self.root / "Cargo.toml").read_text())
        self.assertIn("[profile.release]", (self.root / "Cargo.toml").read_text())

    def test_docs_follow_the_version_and_translations_stay_current(self):
        docs = self.root / version.DOCS
        page = 'IFCNEXT_VERSION=0.1.0, ifcnext-c-0.1.0-linux.zip, ifcnext = "0.1"\n\nSince 0.1.0 this is faster.\n'
        texts = {"en": page, "vi": page.replace("Since", "Từ"), "ja": page}
        for lang, text in texts.items():
            (docs / lang).mkdir(parents=True)
            source = "" if lang == "en" else f'source: "{version.docs_hash(page) if lang == "vi" else "stale"}"\n'
            (docs / lang / "install.mdx").write_text(f'---\ntitle: "x"\n{source}---\n\n{text}', encoding="utf-8")
        self.assertEqual(version.check(self.root), [])
        version.set_version("0.2.0", self.root)
        self.assertEqual(version.check(self.root), [])
        out = {lang: (docs / lang / "install.mdx").read_text(encoding="utf-8") for lang in texts}
        self.assertIn('IFCNEXT_VERSION=0.2.0, ifcnext-c-0.2.0-linux.zip, ifcnext = "0.2"', out["en"])
        self.assertIn("Since 0.1.0", out["en"])
        self.assertIn(f'source: "{version.docs_hash(out["en"])}"', out["vi"])
        self.assertIn('source: "stale"', out["ja"])
        (docs / "ja" / "install.mdx").write_text("ifcnext 0.1.0", encoding="utf-8")
        self.assertTrue(any("ja/install.mdx" in p for p in version.check(self.root)))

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


class Readmes(unittest.TestCase):
    def test_rust_properties_example_is_on_the_crate_page(self):
        # crates.io shows crates/ifcnext/README.md; CI builds and runs the example
        ex = (ROOT / "crates/ifcnext/examples/properties.rs").read_text(encoding="utf-8")
        code = ex[ex.index("use ifcnext::query"):].rstrip()
        self.assertIn(code, (ROOT / "crates/ifcnext/README.md").read_text(encoding="utf-8"))

    def test_python_page_is_the_readme(self):
        src = (ROOT / "packaging/build.py").read_text(encoding="utf-8")
        self.assertIn('(B / "python" / "README.md").read_text(encoding="utf-8")', src)


class PublishCrates(unittest.TestCase):
    @staticmethod
    def meta(*pkgs):
        packages = [{"id": n, "name": n, "version": "1.0.0", "publish": pub,
                     "dependencies": [{"name": d, "kind": k, "path": "x"} for d, k in deps]} for n, pub, deps in pkgs]
        return {"workspace_members": [p["id"] for p in packages], "packages": packages}

    def test_dependencies_go_first(self):
        m = self.meta(("cli", None, [("ops", None), ("core", None)]), ("ops", None, [("core", None), ("edit", None)]),
                      ("edit", None, [("core", None), ("write", None)]), ("write", None, [("core", "dev")]), ("core", None, []))
        self.assertEqual([n for n, _ in publish_crates.publish_order(m)], ["core", "write", "edit", "ops", "cli"])

    def test_unpublished_crates_are_left_out(self):
        m = self.meta(("core", None, []), ("ffi", [], [("core", None)]))
        self.assertEqual(publish_crates.publish_order(m), [("core", "1.0.0")])

    def test_a_published_crate_cannot_need_an_unpublished_one(self):
        with self.assertRaises(SystemExit):
            publish_crates.publish_order(self.meta(("a", None, [("b", None)]), ("b", [], [])))

    def test_the_workspace_order(self):
        names = [n for n, _ in publish_crates.publish_order(publish_crates.metadata())]
        self.assertEqual(names[0], "ifcnext-core")
        self.assertEqual(names[-1], "ifcnext-cli")
        self.assertLess(names.index("ifcnext-edit"), names.index("ifcnext"))
        self.assertNotIn("ifcnext-ffi", names)

    def test_rate_limit(self):
        self.assertIsNone(publish_crates.retry_after("error: 403 Forbidden"))
        self.assertEqual(publish_crates.retry_after("status 429 Too Many Requests"), 600.0)
        later = publish_crates.retry_after("429 ... Please try again after Mon, 01 Jan 2001 00:00:00 GMT")
        self.assertEqual(later, 5)


if __name__ == "__main__":
    unittest.main()
