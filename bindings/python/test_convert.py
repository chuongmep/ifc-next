"""Conversion tests for the Python binding (standard library unittest).

    python -m unittest -v bindings/python/test_convert.py

The library comes from IFCNEXT_LIB (or a bundled native/<rid>/ folder). The fixture is
crates/ifcnext-core/tests/data/wall_opening.ifc (override with IFCNEXT_FIXTURE): seven
objects, among them Wall 'A' (#100, FireRating REI60) with an opening, and a slab.
"""
import os
import shutil
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import ifcnext  # noqa: E402

FIXTURE = os.environ.get("IFCNEXT_FIXTURE") or os.path.join(HERE, "..", "..", "crates", "ifcnext-core", "tests", "data", "wall_opening.ifc")


class ConvertTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.m = ifcnext.open(FIXTURE)
        cls.dir = tempfile.mkdtemp(prefix="ifcnext-py-convert-")

    @classmethod
    def tearDownClass(cls):
        cls.m.close()
        shutil.rmtree(cls.dir, ignore_errors=True)

    def out(self, name):
        return os.path.join(self.dir, name)

    def test_file_from_the_extension(self):
        r = self.m.convert(self.out("w.csv"))
        self.assertEqual(r["format"], "csv")
        self.assertEqual(r["tables"][0]["name"], "elements")
        self.assertEqual(r["tables"][0]["rows"], 7)
        self.assertEqual(len(r["files"]), 1)
        with open(self.out("w.csv"), "rb") as f:
            self.assertTrue(f.read().startswith(b"id,type,"))

    def test_bytes(self):
        data, r = self.m.convert_bytes("csv", types=["IfcWall"], select=["id", "name", "Pset_WallCommon.FireRating"])
        self.assertEqual(data, b"id,name,Pset_WallCommon.FireRating\r\n100,Wall 'A',REI60\r\n")
        self.assertEqual(r["files"], [])
        self.assertEqual(r["bytes"], len(data))
        glb, r = self.m.convert_bytes("glb")
        self.assertEqual(glb[:4], b"glTF")
        self.assertEqual(r["geometry"]["products"], 2)
        with self.assertRaises(ifcnext.Error) as e:
            self.m.convert_bytes("obj")
        self.assertEqual(e.exception.code, "bad_request")
        # bytes even when the options name an output; geometry only for 3D
        data, r = self.m.convert_bytes("csv", output=self.out("never.csv"))  # type: ignore[call-arg]
        self.assertTrue(data.startswith(b"id,type,"))
        self.assertFalse(os.path.exists(self.out("never.csv")))
        self.assertNotIn("geometry", r)

    def test_static_tables_and_overwrite(self):
        r = ifcnext.convert(FIXTURE, self.out("w.sqlite"))
        self.assertEqual([t["name"] for t in r["tables"]], ["elements", "properties", "tree", "model"])
        with open(self.out("w.sqlite"), "rb") as f:
            self.assertEqual(f.read(16), b"SQLite format 3\x00")
        with self.assertRaises(ifcnext.Error) as e:
            ifcnext.convert(FIXTURE, self.out("w.sqlite"))
        self.assertEqual(e.exception.code, "exists")
        r = ifcnext.convert(FIXTURE, self.out("w.sqlite"), overwrite=True, tables=["elements"], wide=True)
        self.assertEqual(len(r["tables"]), 1)
        self.assertGreater(r["tables"][0]["columns"], 12)

    def test_geometry_and_schedule(self):
        r = self.m.convert(self.out("w.glb"), center=True)
        self.assertEqual(r["geometry"]["products"], 2)
        self.assertEqual(r["geometry"]["failed"], 0)
        with self.assertRaises(ifcnext.Error) as e:
            self.m.convert(self.out("w.xer"))
        self.assertEqual(e.exception.code, "bad_request")
        self.assertFalse(os.path.exists(self.out("w.xer")))
        r = self.m.convert(self.out("w.xer"), activities="elements")
        self.assertEqual([t["name"] for t in r["tables"]], ["CALENDAR", "PROJECT", "PROJWBS", "TASK", "TASKPRED"])

    def test_formats(self):
        names = [f["name"] for f in ifcnext.convert_formats()]
        for n in ["csv", "xlsx", "sqlite", "parquet", "duckdb", "xer", "obj", "glb", "gltf", "usd"]:
            self.assertIn(n, names)


if __name__ == "__main__":
    unittest.main()
