"""Validation tests for the Python binding (standard library unittest).

    python -m unittest -v bindings/python/test_validate.py

The library comes from IFCNEXT_LIB (or a bundled native/<rid>/ folder). The fixture is
crates/ifcnext-core/tests/data/wall_opening.ifc (override with IFCNEXT_FIXTURE): Wall 'A'
(#100, Pset_WallCommon.FireRating REI60, no Tag) with an opening, and a slab.
"""
import os
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import ifcnext  # noqa: E402

FIXTURE = os.environ.get("IFCNEXT_FIXTURE") or os.path.join(HERE, "..", "..", "crates", "ifcnext-core", "tests", "data", "wall_opening.ifc")

RULES = [
    r"IfcWall: [Pset_WallCommon.FireRating] =~ '^REI\d+$'",
    {"id": "T", "types": "IfcWall", "check": "[Tag] is not null", "message": "{[Name]} has no tag"},
]


class ValidateTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.m = ifcnext.open(FIXTURE)

    @classmethod
    def tearDownClass(cls):
        cls.m.close()

    def test_unknown_option_is_named(self):
        r = self.m.validate(RULES, max_failure=1)  # type: ignore[call-arg]
        self.assertIn("Did you mean max_failures?", " ".join(r["warnings"]))
        self.assertNotIn("options:", " ".join(self.m.validate(RULES, max_failures=1).get("warnings", [])))

    def test_rules_pass_and_fail(self):
        r = self.m.validate(RULES)
        self.assertFalse(r["ok"])
        self.assertEqual(r["rules"][0]["status"], "passed")
        t = r["rules"][1]
        self.assertEqual((t["id"], t["status"], t["failed"]), ("T", "failed", 1))
        f = t["failures"][0]
        self.assertEqual((f["id"], f["type"], f["result"]), (100, "IFCWALL", "fail"))
        self.assertEqual(f["message"], "Wall 'A' has no tag")

    def test_text_rule_sets_and_options(self):
        r = self.m.validate("# two rules\nIfcWall: true\nIfcSlab: count(elements('IfcWall')) == 1")
        self.assertTrue(r["ok"])
        self.assertEqual(len(r["rules"]), 2)
        r = self.m.validate({"name": "set", "rules": RULES}, max_failures=0, only=["T"])
        self.assertEqual(r["name"], "set")
        self.assertEqual(len(r["rules"]), 1)
        self.assertEqual((r["rules"][0]["failed"], r["rules"][0]["failures"]), (1, []))
        r = self.m.validate(RULES, format="csv")
        self.assertTrue(r["text"].startswith("rule,severity,id,guid,type,name,result,message\n"))
        self.assertTrue(self.m.validate([{"types": "IfcWall", "check": "false", "severity": "warning"}])["ok"])

    def test_evaluate(self):
        v = self.m.evaluate("upper([Name])", types=["IfcWall"])
        self.assertEqual(v[0]["value"], "WALL 'A'")
        self.assertEqual(v[0]["id"], 100)
        v = self.m.evaluate("count(elements('IfcWall'))")
        self.assertEqual((v[0]["id"], v[0]["value"]), (0, 1))
        self.assertIn("not a number", self.m.evaluate("[Name] + 1", types="IfcWall")[0]["error"])

    def test_errors_and_check(self):
        with self.assertRaises(ifcnext.Error) as e:
            self.m.validate(["IfcWall: [Name] =="])
        self.assertEqual(e.exception.code, "bad_request")
        self.assertEqual(ifcnext.check_formula("[A] > 1"), {"ok": True, "fields": ["A"]})
        p = ifcnext.check_formula("lenn(1)")
        self.assertFalse(p["ok"])
        self.assertIn('did you mean "len"', p["problem"]["message"])
        self.assertIn("regex_replace", ifcnext.check_formula()["functions"])

    def test_without_keeping_the_model_open(self):
        r = ifcnext.validate(FIXTURE, RULES)
        self.assertEqual(r["rules"][1]["failed"], 1)


if __name__ == "__main__":
    unittest.main()
