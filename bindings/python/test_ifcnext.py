"""Unit tests for the Python binding (standard library unittest, no pytest needed).

    python -m unittest discover -s bindings/python -p "test_*.py" -v

The library comes from IFCNEXT_LIB, a bundled native/<rid>/ folder or the loader path,
exactly as for users. The fixture is crates/ifcnext/tests/data/wall_opening.ifc
(override with IFCNEXT_FIXTURE).
"""
import gc
import os
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import ifcnext  # noqa: E402

FIXTURE = os.environ.get("IFCNEXT_FIXTURE") or os.path.join(HERE, "..", "..", "crates", "ifcnext", "tests", "data", "wall_opening.ifc")


class Stateless(unittest.TestCase):
    def test_version(self):
        v = ifcnext.version()
        self.assertEqual(v["abi"], ifcnext.ABI_VERSION)
        self.assertIn("elements (stream)", v["model_ops"])
        self.assertRegex(v["version"], r"^\d+\.\d+\.\d+")

    def test_unknown_operation(self):
        with self.assertRaises(ifcnext.Error) as cm:
            ifcnext.call("no_such_op")
        self.assertEqual(cm.exception.code, "unknown_op")

    def test_open_missing_file(self):
        with self.assertRaises(ifcnext.Error) as cm:
            ifcnext.open(FIXTURE + ".missing")
        self.assertIn(cm.exception.code, ("io", "ifc"))
        self.assertTrue(cm.exception.message)

    def test_rid(self):
        self.assertRegex(ifcnext._rid(), r"^(win|linux|osx)-(x64|arm64|x86)$")


class ModelTests(unittest.TestCase):
    def setUp(self):
        self.m = ifcnext.open(FIXTURE)

    def tearDown(self):
        self.m.close()

    def test_info(self):
        info = self.m.info()
        self.assertEqual(info["schema"], "IFC4")
        self.assertEqual(info["entities"], 69)
        self.assertEqual(info["types"]["IFCWALL"], 1)

    def test_count(self):
        self.assertEqual(self.m.count(types=["IfcWall"]), 1)
        self.assertEqual(self.m.count(types=["IfcWall", "IfcSlab"]), 2)
        self.assertEqual(self.m.count(types=["IfcDoor"]), 0)

    def test_count_exact_types(self):
        # types match exactly; supertypes are not expanded (site/docs/querying.html)
        self.assertEqual(self.m.count(types=["IfcElement"]), 0)
        self.assertEqual(self.m.count(types=["ifcwall"]), 1)  # case-insensitive

    def test_get(self):
        wall, missing = self.m.get([100, 999999])
        self.assertEqual(wall["type"], "IFCWALL")
        self.assertEqual(wall["args"][2], "Wall 'A'")
        self.assertIsNone(missing)

    def test_elements_select(self):
        recs = list(self.m.elements(types=["IfcWall", "IfcSlab"], select=["id", "name"]))
        self.assertEqual(sorted(r["id"] for r in recs), [100, 300])
        for r in recs:
            self.assertEqual(set(r), {"id", "name"})

    def test_elements_limit(self):
        self.assertEqual(len(list(self.m.elements(limit=1))), 1)

    def test_elements_bad_filter(self):
        with self.assertRaises(ifcnext.Error) as cm:
            list(self.m.elements(where=["bad"]))
        self.assertEqual(cm.exception.code, "bad_request")

    def test_stream_early_exit_releases(self):
        # leaving a stream early must not leak or break later calls
        for _ in range(200):
            for _rec in self.m.elements():
                break
        gc.collect()
        self.assertEqual(self.m.count(types=["IfcWall"]), 1)

    def test_entities(self):
        walls = list(self.m.entities(type="IfcWall"))
        self.assertEqual([w["id"] for w in walls], [100])

    def test_generic_group(self):
        g = self.m.call("group", by=["type"])
        rows = {r["keys"][0]: r["count"] for r in g["rows"]}
        self.assertEqual(rows["IFCWALL"], 1)
        self.assertEqual(rows["IFCSLAB"], 1)

    def test_closed_model(self):
        self.m.close()
        with self.assertRaises(ifcnext.Error) as cm:
            self.m.info()
        self.assertEqual(cm.exception.code, "closed")
        self.m.close()  # closing twice is fine

    def test_context_manager(self):
        with ifcnext.open(FIXTURE) as m2:
            self.assertEqual(m2.count(types=["IfcSlab"]), 1)
        with self.assertRaises(ifcnext.Error):
            m2.info()


if __name__ == "__main__":
    unittest.main()
