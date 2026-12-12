"""Clash detection unit tests for the Python binding (standard library unittest).

    python -m unittest discover -s bindings/python -p "test_*.py" -v

The library comes from IFCNEXT_LIB (or a bundled native/<rid>/ folder). The fixture is
crates/ifcnext-core/tests/data/clash.ifc (override with IFCNEXT_CLASH_FIXTURE): one storey,
Wall A (#36), Wall A copy (#44), Beam 1 (#52) through both walls, Rail 1 (#60) 3 cm from
the walls and Column far (#68) touching nothing.
"""
import os
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import ifcnext  # noqa: E402

FIXTURE = os.environ.get("IFCNEXT_CLASH_FIXTURE") or os.path.join(HERE, "..", "..", "crates", "ifcnext-core", "tests", "data", "clash.ifc")

W = "1imbKJ$rbU8vnC6J$fTCGl"  # Wall A
C = "0o_W5bz5zHfQHZwkLdRPL2"  # Wall A copy
B = "01GrTtnQ5V0f7ZzvXeFVBS"  # Beam 1
R = "3lK0iS1APSpRN6RGjhSvyT"  # Rail 1
EPS = 1e-6


def key(g1, g2):
    return "|".join(sorted([g1, g2]))


def names(c):
    return {c["a"]["name"], c["b"]["name"]}


class ClashTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.m = ifcnext.open(FIXTURE)

    @classmethod
    def tearDownClass(cls):
        cls.m.close()

    def assertVec(self, got, want):
        self.assertIsInstance(got, list)
        self.assertEqual(len(got), len(want))
        for g, w in zip(got, want):
            self.assertIsInstance(g, (int, float))
            self.assertAlmostEqual(g, w, delta=EPS)

    def assertBox(self, got, want):
        self.assertIsInstance(got, list)
        self.assertEqual(len(got), 2)
        self.assertVec(got[0], want[0])
        self.assertVec(got[1], want[1])

    def assertBad(self, fn, text, code="bad_request"):
        with self.assertRaises(ifcnext.Error) as cm:
            fn()
        self.assertEqual(cm.exception.code, code)
        self.assertIn(text, cm.exception.message)

    def hard(self):
        return self.m.clash([{"kind": "hard"}])

    # 1
    def test_report_shape(self):
        r = self.hard()
        self.assertEqual(r["units"], "m")
        self.assertEqual(r["models"], ["clash"])
        self.assertEqual(r["elements"], 5)
        self.assertEqual(r["triangles"], 60)
        self.assertEqual(r["errors"], [])
        self.assertIsInstance(r["mesh_ms"], (int, float))
        self.assertGreaterEqual(r["mesh_ms"], 0)
        self.assertEqual(len(r["tests"]), 1)
        t = r["tests"][0]
        test = t["test"]
        self.assertEqual(test["kind"], "hard")
        self.assertEqual(test["name"], "hard")
        self.assertAlmostEqual(test["tolerance"], 0.001, delta=EPS)
        self.assertEqual(test["limit"], 10000)
        self.assertIsNone(test.get("b"))
        self.assertIs(test["ignore"]["related"], True)
        self.assertIs(test["ignore"]["same_model"], False)
        for k in ("count", "listed", "candidates", "checked"):
            self.assertIsInstance(t[k], int, k)
            self.assertEqual(t[k], 3, k)
        self.assertIsInstance(t["ms"], (int, float))
        self.assertGreaterEqual(t["ms"], 0)
        self.assertIsInstance(t["clashes"], list)

    # 2
    def test_hard_details(self):
        cs = self.hard()["tests"][0]["clashes"]
        self.assertEqual(len(cs), 3)
        c0, c1, c2 = cs
        self.assertEqual((c0["a"]["name"], c0["b"]["name"]), ("Wall A", "Wall A copy"))
        self.assertAlmostEqual(c0["distance"], -0.2, delta=EPS)
        self.assertVec(c0["point"], [2, 0.1, 1.5])
        self.assertBox(c0["box"], [[0, 0, 0], [4, 0.2, 3]])
        self.assertEqual(c0["key"], key(W, C))
        self.assertEqual(c0["key"], "0o_W5bz5zHfQHZwkLdRPL2|1imbKJ$rbU8vnC6J$fTCGl")

        self.assertEqual(c1["a"], {"model": "clash", "id": 36, "guid": W, "type": "IFCWALL", "name": "Wall A", "storey": "Level 1"})
        self.assertEqual(c1["b"], {"model": "clash", "id": 52, "guid": B, "type": "IFCBEAM", "name": "Beam 1", "storey": "Level 1"})
        self.assertIsInstance(c1["a"]["id"], int)
        self.assertIsInstance(c1["distance"], float)
        self.assertAlmostEqual(c1["distance"], -0.2, delta=EPS)
        self.assertVec(c1["point"], [1.15, 0.1, 2.15])
        self.assertBox(c1["box"], [[1, 0, 2], [1.3, 0.2, 2.3]])
        self.assertEqual(c1["key"], "01GrTtnQ5V0f7ZzvXeFVBS|1imbKJ$rbU8vnC6J$fTCGl")

        self.assertEqual((c2["a"]["name"], c2["b"]["name"]), ("Wall A copy", "Beam 1"))
        self.assertAlmostEqual(c2["distance"], -0.2, delta=EPS)
        self.assertEqual(c2["key"], "01GrTtnQ5V0f7ZzvXeFVBS|0o_W5bz5zHfQHZwkLdRPL2")

        for c in cs:
            self.assertNotEqual(c["a"]["id"], 68)
            self.assertNotEqual(c["b"]["id"], 68)

    # 3
    def test_clearance(self):
        t = self.m.clash([{"kind": "clearance", "tolerance": 0.05}])["tests"][0]
        self.assertEqual(t["count"], 5)
        rail = [c for c in t["clashes"] if "Rail 1" in names(c)]
        self.assertEqual(len(rail), 2)
        self.assertEqual({c["key"] for c in rail}, {key(W, R), key(C, R)})
        for c in rail:
            self.assertIn(names(c), ({"Wall A", "Rail 1"}, {"Wall A copy", "Rail 1"}))
            self.assertAlmostEqual(c["distance"], 0.03, delta=EPS)
            self.assertAlmostEqual(c["point"][1], 0.215, delta=EPS)
            self.assertAlmostEqual(c["box"][0][1], 0.2, delta=EPS)
            self.assertAlmostEqual(c["box"][1][1], 0.23, delta=EPS)

        sel = {"a": {"types": ["IfcMember"]}, "b": {"types": ["IfcWall"]}}
        r = self.m.clash([dict(kind="clearance", tolerance=0.02, **sel)])
        self.assertEqual(r["tests"][0]["count"], 0)
        r = self.m.clash([dict(kind="clearance", tolerance=0.05, **sel)])
        self.assertEqual(r["elements"], 3)
        t = r["tests"][0]
        self.assertEqual(t["count"], 2)
        c = t["clashes"][0]
        self.assertEqual((c["a"]["name"], c["b"]["name"]), ("Wall A", "Rail 1"))
        self.assertEqual(c["key"], "1imbKJ$rbU8vnC6J$fTCGl|3lK0iS1APSpRN6RGjhSvyT")

    # 4
    def test_duplicate(self):
        t = self.m.clash([{"kind": "duplicate"}])["tests"][0]
        self.assertEqual((t["count"], t["candidates"], t["checked"]), (1, 3, 3))
        c = t["clashes"][0]
        self.assertEqual(names(c), {"Wall A", "Wall A copy"})
        self.assertEqual(c["key"], key(W, C))
        self.assertAlmostEqual(c["distance"], 0.0, delta=EPS)

    # 5
    def test_select_by_type(self):
        r = self.m.clash([{"kind": "hard", "name": "beam x wall", "a": {"types": ["IfcBeam"]}, "b": {"types": ["IfcWall"]}}])
        self.assertEqual(r["elements"], 3)
        t = r["tests"][0]
        self.assertEqual(t["count"], 2)
        self.assertEqual(t["test"]["name"], "beam x wall")
        got = [names(c) for c in t["clashes"]]
        self.assertCountEqual(got, [{"Wall A", "Beam 1"}, {"Wall A copy", "Beam 1"}])

        r = self.m.clash([{"kind": "hard", "a": {"types": ["ifcbe*"]}, "b": {"types": ["IfcWall"]}}])
        self.assertEqual(r["tests"][0]["count"], 2)

    # 6
    def test_select_by_where(self):
        r = self.m.clash([{"kind": "hard", "a": {"where": ["name=Beam 1"]}, "b": {"types": ["IfcWall"]}}])
        self.assertEqual(r["tests"][0]["count"], 2)
        r = self.m.clash([{"kind": "hard", "a": {"where": ["name=Beam 1"]}}])
        self.assertEqual(r["elements"], 1)
        self.assertEqual(r["tests"][0]["count"], 0)

    # 7
    def test_limit(self):
        t = self.m.clash([{"kind": "hard", "limit": 1}])["tests"][0]
        self.assertEqual(t["count"], 3)
        self.assertEqual(t["listed"], 1)
        self.assertEqual(len(t["clashes"]), 1)

    # 8
    def test_ignore_same_type(self):
        t = self.m.clash([{"kind": "hard", "ignore": {"same": ["type"]}}])["tests"][0]
        self.assertEqual((t["count"], t["candidates"], t["checked"]), (2, 3, 2))
        for c in t["clashes"]:
            self.assertNotEqual(names(c), {"Wall A", "Wall A copy"})

    # 9
    def test_several_tests_in_order(self):
        r = self.m.clash([{"kind": "hard", "name": "first"}, {"kind": "duplicate", "name": "second"}])
        self.assertEqual(len(r["tests"]), 2)
        self.assertEqual(r["tests"][0]["test"]["name"], "first")
        self.assertEqual(r["tests"][0]["count"], 3)
        self.assertEqual(r["tests"][1]["test"]["name"], "second")
        self.assertEqual(r["tests"][1]["count"], 1)

    # 10
    def test_model_name(self):
        r = self.m.clash([{"kind": "hard"}], name="site")
        self.assertEqual(r["models"], ["site"])
        cs = r["tests"][0]["clashes"]
        self.assertTrue(cs)
        for c in cs:
            self.assertEqual(c["a"]["model"], "site")
            self.assertEqual(c["b"]["model"], "site")

    # 11
    def test_static_two_models(self):
        r = ifcnext.clash(
            [{"path": FIXTURE, "name": "arch"}, {"path": FIXTURE, "name": "mep"}],
            [{"kind": "hard", "a": {"models": ["arch"], "types": ["IfcWall"]}, "b": {"models": ["mep"], "types": ["IfcBeam"]}}],
        )
        self.assertEqual(r["models"], ["arch", "mep"])
        self.assertEqual(r["elements"], 3)
        t = r["tests"][0]
        self.assertEqual(t["count"], 2)
        c = t["clashes"][0]
        self.assertEqual((c["a"]["model"], c["a"]["id"], c["a"]["name"]), ("arch", 36, "Wall A"))
        self.assertEqual((c["b"]["model"], c["b"]["id"], c["b"]["name"]), ("mep", 52, "Beam 1"))
        self.assertAlmostEqual(c["distance"], -0.2, delta=EPS)
        self.assertEqual(c["key"], "01GrTtnQ5V0f7ZzvXeFVBS|1imbKJ$rbU8vnC6J$fTCGl")

    # 12
    def test_static_plain_path(self):
        r = ifcnext.clash([FIXTURE], [{"kind": "duplicate"}])
        self.assertEqual(r["models"], ["clash"])
        self.assertEqual(r["tests"][0]["count"], 1)

    # 13
    def test_errors(self):
        m = self.m
        self.assertBad(lambda: m.clash([{"kind": "nope"}]), 'unknown kind "nope"')
        self.assertBad(lambda: m.clash([]), "no tests given")
        self.assertBad(lambda: m.clash([{"kind": "clearance", "tolerance": -1}]), "tolerance")
        self.assertBad(lambda: m.clash([{"kind": "hard", "a": {"where": ["bad filter"]}}]), "bad filter")
        self.assertBad(lambda: ifcnext.clash([{"path": FIXTURE}, {"path": FIXTURE}], [{"kind": "hard"}]), "two models are named")
        self.assertBad(lambda: ifcnext.clash([], [{"kind": "hard"}]), "models")
        with self.assertRaises(ifcnext.Error) as cm:
            ifcnext.clash([FIXTURE + ".missing"], [{"kind": "hard"}])
        self.assertNotEqual(cm.exception.code, "bad_request")
        self.assertEqual(m.clash([{"kind": "duplicate"}])["tests"][0]["count"], 1)

    # 14
    def test_value_types(self):
        r = self.hard()
        self.assertIsInstance(r["units"], str)
        self.assertIsInstance(r["models"], list)
        self.assertIsInstance(r["elements"], int)
        self.assertIsInstance(r["triangles"], int)
        self.assertIsInstance(r["errors"], list)
        self.assertIsInstance(r["tests"][0]["test"], dict)
        for c in r["tests"][0]["clashes"]:
            self.assertEqual(set(c), {"key", "a", "b", "distance", "point", "box"})
            self.assertIsInstance(c["key"], str)
            self.assertIsInstance(c["distance"], float)
            self.assertEqual(len(c["point"]), 3)
            self.assertTrue(all(isinstance(v, float) for v in c["point"]))
            self.assertEqual([len(p) for p in c["box"]], [3, 3])
            self.assertTrue(all(isinstance(v, float) for p in c["box"] for v in p))
            for side in (c["a"], c["b"]):
                self.assertEqual(set(side), {"model", "id", "guid", "type", "name", "storey"})
                self.assertIsInstance(side["id"], int)
                self.assertNotIsInstance(side["id"], bool)
                self.assertIsInstance(side["guid"], str)
                self.assertEqual(len(side["guid"]), 22)
                self.assertIsInstance(side["type"], str)


if __name__ == "__main__":
    unittest.main()
