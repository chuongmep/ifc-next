"""Unit tests for packaging/third_party.py on a fake `cargo metadata` (no cargo needed).

    python -m unittest discover -s packaging/tests -v
"""
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "packaging"))
import third_party as tp  # noqa: E402

APACHE = "Apache License\nVersion 2.0, January 2004\n\nTERMS AND CONDITIONS"
MIT_A = "MIT License\n\nCopyright (c) A\n\nPermission is hereby granted"


class FakeWorkspace(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="ifcnext-3p-test-"))
        self.packages, self.nodes = [], []
        self.members = []

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)

    def crate(self, name, license=None, files=None, deps=(), member=False, proc_macro=False, authors=()):
        """deps: (name, kind) with kind None (normal), 'dev' or 'build'."""
        d = self.tmp / name
        d.mkdir()
        (d / "Cargo.toml").write_text("")
        for fname, text in (files or {}).items():
            (d / fname).parent.mkdir(parents=True, exist_ok=True)
            (d / fname).write_bytes(text.encode())
        pid = f"{name}-id"
        self.packages.append({
            "id": pid, "name": name, "version": "1.0.0", "license": license, "license_file": None,
            "source": None if member else "registry+https://github.com/rust-lang/crates.io-index",
            "manifest_path": str(d / "Cargo.toml"), "authors": list(authors),
            "targets": [{"kind": ["proc-macro"] if proc_macro else ["lib"]}],
        })
        self.nodes.append({"id": pid, "deps": [{"pkg": f"{n}-id", "dep_kinds": [{"kind": k, "target": None}]} for n, k in deps]})
        if member:
            self.members.append(pid)
        return pid

    def meta(self):
        return {"packages": self.packages, "resolve": {"nodes": self.nodes}, "workspace_members": self.members}


class Closure(FakeWorkspace):
    def test_normal_dependencies_only(self):
        self.crate("shipped", member=True, deps=[("a", None), ("devonly", "dev"), ("buildonly", "build"), ("derive", None)])
        self.crate("a", "MIT", {"LICENSE": MIT_A}, deps=[("b", None)])
        self.crate("b", "MIT", {"LICENSE": MIT_A})
        self.crate("devonly", "MIT", {"LICENSE": MIT_A})
        self.crate("buildonly", "MIT", {"LICENSE": MIT_A})
        self.crate("derive", "MIT", {"LICENSE": MIT_A}, deps=[("syn", None)], proc_macro=True)
        self.crate("syn", "MIT", {"LICENSE": MIT_A})
        used = tp.closure(self.meta(), ["shipped"])
        self.assertEqual({i.removesuffix("-id") for i in used}, {"shipped", "a", "b"})

    def test_used_in_tags(self):
        self.crate("one", member=True, deps=[("a", None)])
        self.crate("two", member=True, deps=[("a", None), ("b", None)])
        self.crate("a", "MIT", {"LICENSE": MIT_A})
        self.crate("b", "MIT", {"LICENSE": MIT_A})
        roots = {"one": ("x", "first"), "two": ("y", "second")}
        text = tp.render(self.meta(), roots)
        self.assertRegex(text, r"\na 1\.0\.0 +MIT +x,y +1\n")
        self.assertRegex(text, r"\nb 1\.0\.0 +MIT +y +1\n")
        self.assertNotIn("\none 1.0.0", text, "workspace crates are ours, not third-party")


class Texts(FakeWorkspace):
    def test_license_files_found(self):
        self.crate("c", "MIT OR Apache-2.0", {"LICENSE-MIT": MIT_A, "LICENSE-APACHE": APACHE, "NOTICE": "n", "COPYING.txt": "c",
                                              "LICENSES/Zlib.txt": "z", "README.md": "no", "src/lib.rs": "no"})
        names = [n for n, _ in tp.license_files(self.packages[0])]
        self.assertEqual(names, ["COPYING.txt", "LICENSE-APACHE", "LICENSE-MIT", "LICENSES/Zlib.txt", "NOTICE"])

    def test_normalized_line_ends(self):
        self.assertEqual(tp.normalize(b"\xef\xbb\xbfa  \r\nb\r\n\r\n"), "a\nb")

    def test_identical_texts_printed_once(self):
        self.crate("root", member=True, deps=[("a", None), ("b", None)])
        self.crate("a", "Apache-2.0", {"LICENSE": APACHE})
        self.crate("b", "Apache-2.0", {"LICENSE-APACHE": "  " + APACHE.replace("\n", "\r\n    ") + "\n"})
        text = tp.render(self.meta(), {"root": ("r", "it")})
        self.assertEqual(text.count("TERMS AND CONDITIONS"), 1)
        self.assertIn("[1] LICENSE, LICENSE-APACHE\nused by: a 1.0.0, b 1.0.0\n", text)
        self.assertIn("2 crates, 1 distinct license texts.", text)

    def test_different_copyright_lines_are_kept(self):
        self.crate("root", member=True, deps=[("a", None), ("b", None)])
        self.crate("a", "MIT", {"LICENSE": MIT_A})
        self.crate("b", "MIT", {"LICENSE": MIT_A.replace("(c) A", "(c) B")})
        text = tp.render(self.meta(), {"root": ("r", "it")})
        self.assertIn("Copyright (c) A", text)
        self.assertIn("Copyright (c) B", text)

    def test_crate_without_files_gets_a_copied_text(self):
        self.crate("root", member=True, deps=[("bare", None)])
        self.crate("bare", "MIT OR Apache-2.0", {}, authors=["Jane <j@example.org>"])
        self.crate("donor", "MIT OR Apache-2.0", {"LICENSE-MIT": MIT_A, "LICENSE-APACHE": APACHE})
        text = tp.render(self.meta(), {"root": ("r", "it")})
        self.assertIn("Permission is hereby granted", text)  # MIT, the first of the OR
        self.assertNotIn("TERMS AND CONDITIONS", text)
        self.assertIn("bare 1.0.0 ships no license file: its MIT text here is copied from donor 1.0.0 (LICENSE-MIT)", " ".join(text.split()))
        self.assertIn("Jane", text)
        self.assertNotIn("License text not found", text)

    def test_and_needs_every_text(self):
        self.crate("root", member=True, deps=[("bare", None)])
        self.crate("bare", "Apache-2.0 AND ISC", {})
        self.crate("donor", "Apache-2.0", {"LICENSE": APACHE})
        text = tp.render(self.meta(), {"root": ("r", "it")})
        self.assertIn("TERMS AND CONDITIONS", text)
        self.assertIn("License text not found for: bare 1.0.0 (ISC)", text)

    def test_spdx_ids(self):
        self.assertEqual(tp.spdx_ids("MIT/Apache-2.0"), ["MIT", "Apache-2.0"])
        self.assertEqual(tp.spdx_ids("(MIT OR Apache-2.0) AND Unicode-3.0"), ["MIT", "Apache-2.0", "Unicode-3.0"])
        self.assertEqual(tp.spdx_ids("Apache-2.0 WITH LLVM-exception OR MIT"), ["Apache-2.0", "MIT"])


class Committed(unittest.TestCase):
    def test_file_is_committed_and_generated(self):
        text = (ROOT / "THIRD-PARTY-LICENSES.txt").read_text(encoding="utf-8")
        self.assertTrue(text.startswith("THIRD-PARTY SOFTWARE NOTICES AND LICENSES\n"))
        self.assertIn("Generated by packaging/third_party.py", text)
        self.assertNotIn("License text not found", text)


if __name__ == "__main__":
    unittest.main()
