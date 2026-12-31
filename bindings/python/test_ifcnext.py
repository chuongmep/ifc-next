"""Unit tests for the Python binding (standard library unittest, no pytest needed).

    python -m unittest discover -s bindings/python -p "test_*.py" -v

The library comes from IFCNEXT_LIB, a bundled native/<rid>/ folder or this folder,
exactly as for users. The fixture is crates/ifcnext-core/tests/data/wall_opening.ifc
(override with IFCNEXT_FIXTURE).
"""
import contextlib
import gc
import io
import json
import os
import pathlib
import re
import shutil
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import ifcnext  # noqa: E402

FIXTURE = os.environ.get("IFCNEXT_FIXTURE") or os.path.join(HERE, "..", "..", "crates", "ifcnext-core", "tests", "data", "wall_opening.ifc")


class Stateless(unittest.TestCase):
    def test_version(self):
        v = ifcnext.version()
        self.assertEqual(v["abi"], ifcnext.ABI_VERSION)
        self.assertIn("elements (stream)", v["model_ops"])
        self.assertRegex(v["version"], r"^\d+\.\d+\.\d+")
        self.assertEqual(ifcnext.__version__, v["version"])
        with self.assertRaises(AttributeError):
            ifcnext.no_such_attribute  # noqa: B018

    def test_static_ops(self):
        self.assertEqual(ifcnext.version()["static_ops"], ["version", "create", "edit", "merge", "clash", "convert", "validate", "validate_check", "log", "diagnostics"])

    def test_diagnostics(self):
        d = ifcnext.diagnostics()
        self.assertEqual(d["abi"], 1)
        self.assertTrue(d["version"])
        self.assertIsInstance(d["recent"], list)
        self.assertIn(d["build"], ("debug", "release"))
        self.assertEqual(d["host"], "c-abi")
        self.assertLessEqual(len(ifcnext.diagnostics(recent=1)["recent"]), 1)

    def test_set_log(self):
        before = ifcnext.set_log()
        try:
            c = ifcnext.set_log(level="debug")
            self.assertEqual(c["level"], "debug")
            self.assertEqual(c["file"], before["file"])  # KEEP: unchanged
            self.assertEqual(c["capacity"], 500)
            ifcnext.version()
            recs = ifcnext.log_records(c["seq"])
            self.assertTrue(any(r.get("op") == "version" for r in recs), recs)
            self.assertTrue(all(r["seq"] > c["seq"] for r in recs))
            self.assertIsNone(ifcnext.set_log(file=None)["file"])
        finally:
            ifcnext.set_log(level=before["level"], file=before["file"], stderr=before["stderr"])
        self.assertEqual(ifcnext.set_log()["level"], before["level"])

    def test_set_log_bad_level(self):
        with self.assertRaises(ifcnext.Error) as cm:
            ifcnext.set_log(level="loud")  # type: ignore[arg-type]
        self.assertEqual(cm.exception.code, "bad_request")

    def test_unknown_operation(self):
        with self.assertRaises(ifcnext.Error) as cm:
            ifcnext.call("no_such_op")
        self.assertEqual(cm.exception.code, "unknown_op")

    def test_open_missing_file(self):
        with self.assertRaises(ifcnext.Error) as cm:
            ifcnext.open(FIXTURE + ".missing")
        self.assertEqual(cm.exception.code, "io")
        self.assertTrue(cm.exception.message)

    def test_open_folder(self):
        with self.assertRaises(ifcnext.Error) as cm:
            ifcnext.open(HERE)
        self.assertEqual(cm.exception.code, "io")
        self.assertIn("is a folder", cm.exception.message)

    def test_numbers_of_numpy(self):
        class Scalar:  # what json meets in numpy.int64, without the dependency
            def tolist(self):
                return 7

        self.assertEqual(json.loads(ifcnext._req("x", {"a": [Scalar()], "p": pathlib.Path("m.ifc")})), {"op": "x", "a": [7], "p": "m.ifc"})
        with self.assertRaisesRegex(TypeError, "type object cannot be sent"):
            ifcnext._req("x", {"a": object()})

    def test_nan_says_where(self):
        for bad in (float("nan"), float("inf")):
            with self.assertRaises(ifcnext.Error) as cm:
                ifcnext.call("create", ops=[{"op": "wall"}, {"op": "wall", "properties": {"Pset_A": {"Width": bad}}}])
            self.assertEqual(cm.exception.code, "bad_request")
            self.assertTrue(cm.exception.message.startswith("ops[1].properties.Pset_A.Width is NaN"), cm.exception.message)

    def test_rid(self):
        self.assertRegex(ifcnext._rid(), r"^(win|linux|linux-musl|osx)-(x64|arm64|x86)$")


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
        # types match exactly; supertypes are not expanded (ifcnext.org/docs/querying.html)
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

    def test_group(self):
        g = self.m.group(["storey", "type"], types=["IfcWall", "IfcSlab"], sum=["Qto_WallBaseQuantities.Length"])
        self.assertIsInstance(g, dict)  # typed as GroupResult, still a plain dict
        self.assertEqual(g["by"], ["storey", "type"])
        self.assertEqual(g["sum"], ["Qto_WallBaseQuantities.Length"])
        rows = {tuple(r["keys"]): r for r in g["rows"]}
        self.assertEqual(rows[("Level 1", "IFCWALL")]["count"], 1)
        self.assertEqual(rows[("Level 1", "IFCWALL")]["sums"], [4000.0])
        self.assertEqual(rows[("Level 1", "IFCSLAB")]["sums"], [0.0])
        # one field as a string; no sum gives an empty list
        g = self.m.group("type", where=["Pset_WallCommon.IsExternal=true"])
        self.assertEqual(g["sum"], [])
        self.assertEqual([(r["keys"], r["count"], r["sums"]) for r in g["rows"]], [(["IFCWALL"], 1, [])])
        self.assertEqual(g, self.m.call("group", by=["type"], where=["Pset_WallCommon.IsExternal=true"]))

    def test_tree(self):
        roots = self.m.tree()
        self.assertEqual([(r["type"], r["name"]) for r in roots], [("IFCPROJECT", "Demo École")])
        storey = roots[0]["children"][0]["children"][0]["children"][0]
        self.assertEqual((storey["type"], storey["name"]), ("IFCBUILDINGSTOREY", "Level 1"))
        self.assertEqual([(c["id"], c["type"], c["name"]) for c in storey["children"]],
                         [(100, "IFCWALL", "Wall 'A'"), (300, "IFCSLAB", "Slab")])
        self.assertEqual(len(storey["children"][0]["guid"]), 22)
        self.assertEqual(storey["children"][0]["children"], [])
        self.assertEqual(roots, self.m.call("tree"))

    def test_units(self):
        u = self.m.units(["Qto_WallBaseQuantities.Length", "Pset_WallCommon.FireRating"])
        self.assertEqual(u["project"]["LENGTHUNIT"], "mm")
        self.assertEqual(u["fields"], {"Qto_WallBaseQuantities.Length": "mm"})
        self.assertEqual(self.m.units()["fields"], {})

    def test_materials(self):
        r = self.m.materials(types=["IfcWall"])
        self.assertEqual(r["units"]["volume"], "m³")
        self.assertEqual(len(r["elements"]), self.m.count(types=["IfcWall"]))
        self.assertAlmostEqual(sum(t["volume"] for t in r["materials"]), sum(e["volume"] or 0 for e in r["elements"]))
        self.assertNotIn("elements", self.m.materials(list=False))

    def test_readme_examples(self):
        # the page on pypi.org (bindings/python/README.md): every example runs, in order
        with open(os.path.join(HERE, "README.md"), encoding="utf-8") as f:
            blocks = re.findall(r"```python\n(.*?)```", f.read(), re.S)
        self.assertGreaterEqual(len(blocks), 5)
        cwd = os.getcwd()
        with tempfile.TemporaryDirectory() as d:
            shutil.copy(FIXTURE, os.path.join(d, "model.ifc"))
            os.chdir(d)
            try:
                ns = {"ifcnext": ifcnext}
                with contextlib.redirect_stdout(io.StringIO()) as out:
                    exec(blocks[0], ns)
                    with ifcnext.open("model.ifc") as ns["m"]:
                        for b in blocks[1:]:
                            exec(b, ns)
            finally:
                os.chdir(cwd)
        self.assertIn("Qto_WallBaseQuantities.Length = 4000 mm", out.getvalue())
        self.assertIn("Pset_WallCommon.FireRating = REI60\n", out.getvalue())

    def test_group_bad_request(self):
        with self.assertRaises(ifcnext.Error) as cm:
            self.m.group(["type"], where=["bad"])
        self.assertEqual(cm.exception.code, "bad_request")

    def test_clash(self):
        r = self.m.clash([{"kind": "hard"}])
        self.assertIsInstance(r, dict)  # typed as ClashReport, still a plain dict
        self.assertEqual(r["units"], "m")
        self.assertEqual(r["models"], ["wall_opening"])
        self.assertEqual(r["elements"], 2)
        self.assertEqual(len(r["tests"]), 1)
        self.assertEqual(r["tests"][0]["count"], 0)
        self.assertEqual(self.m.clash([{"kind": "hard"}], name="x")["models"], ["x"])

    def test_clash_static(self):
        r = ifcnext.clash([{"path": FIXTURE, "name": "a"}, {"path": FIXTURE, "name": "b"}], [{"kind": "duplicate"}])
        self.assertEqual(r["models"], ["a", "b"])
        self.assertEqual(r["elements"], 4)
        t = r["tests"][0]
        self.assertEqual(t["count"], 2)
        c = t["clashes"][0]
        self.assertEqual((c["a"]["model"], c["b"]["model"]), ("a", "b"))
        self.assertEqual(c["a"]["guid"], "0aS3BCk291UvhgP2a6eflL")
        self.assertEqual(c["key"], "0aS3BCk291UvhgP2a6eflL|0aS3BCk291UvhgP2a6eflL")
        self.assertEqual(c["distance"], 0)
        # the same file twice without names: duplicate model names
        with self.assertRaises(ifcnext.Error) as cm:
            ifcnext.clash([FIXTURE, FIXTURE], [{"kind": "duplicate"}])
        self.assertEqual(cm.exception.code, "bad_request")

    def test_get_entity(self):
        wall = self.m.get_entity(100)
        self.assertEqual(wall, self.m.get([100])[0])
        self.assertEqual((wall["id"], wall["type"], wall["args"][2]), (100, "IFCWALL", "Wall 'A'"))
        self.assertIsNone(self.m.get_entity(999999))

    def test_record_helpers(self):
        rec = next(self.m.elements(types=["IfcWall"], select=["props", "Pset_WallCommon.IsExternal"]))
        self.assertIs(ifcnext.get_property(rec, "Pset_WallCommon", "IsExternal"), True)
        self.assertEqual(ifcnext.get_property(rec, "Pset_WallCommon", "FireRating"), "REI60")
        self.assertEqual(ifcnext.get_property(rec, "Qto_WallBaseQuantities", "Length"), 4000)
        self.assertIsNone(ifcnext.get_property(rec, "Pset_WallCommon", "Missing"))
        self.assertEqual(ifcnext.get_property(rec, "Nope", "X", default=0), 0)
        self.assertIs(ifcnext.get_value(rec, "Pset_WallCommon.IsExternal"), True)
        self.assertEqual(ifcnext.get_value(rec, "name", "?"), "?")  # not selected
        flat = next(self.m.elements(types=["IfcWall"], select=["Pset_WallCommon.FireRating"]))
        self.assertEqual(ifcnext.get_property(flat, "Pset_WallCommon", "FireRating"), "REI60")  # "Pset.Name" field

    def test_typed_dicts_are_plain_dicts(self):
        self.assertIs(type(self.m.info()), dict)
        self.assertIs(type(next(self.m.elements(limit=1))), dict)
        self.assertEqual(ifcnext.ElementRecord(id=1, name="x"), {"id": 1, "name": "x"})
        self.assertEqual(ifcnext.WallOptions.__required_keys__, frozenset())
        self.assertEqual(ifcnext.ElementRef.__required_keys__, {"id", "guid"})
        self.assertEqual(ifcnext.OpeningRef.__optional_keys__, {"fill"})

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


import tempfile  # noqa: E402


class Writing(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp(prefix="ifcnext_py_")

    def path(self, name):
        return os.path.join(self.dir, name)

    def test_apartment(self):
        p = self.path("flat.ifc")
        with ifcnext.Writer(p, units="mm", project="Flat", seed="t") as w:
            self.assertEqual(w.description["kind"], "writer")
            w.storey("Level 1", 0)
            w.material("Brick", "#EDE6DA")
            south = w.wall([0, 0], [6000, 0], thickness=200, height=3000, external=True, material="Brick",
                           openings=[{"offset": 1000, "width": 900, "height": 2100, "name": "D1"},
                                     {"offset": 3000, "width": 1500, "height": 1200, "sill": 900, "name": "W1"}])
            self.assertEqual(len(south["openings"]), 2)
            self.assertEqual(len(south["openings"][0]["fill"]["guid"]), 22)
            w.slab(rect=[0, 0, 6000, 4000], thickness=200)
            w.space(3000, rect=[0, 0, 6000, 4000], name="101", long_name="Living")
            w.column([5800, 3800], 3000, width=300)
            w.beam([0, 4000, 3000], [6000, 4000, 3000], 200, 400, justify="top")
            w.box("IfcFurniture", [1000, 2000, 0], [3000, 3000, 800], name="Sofa")
            w.opening(south["id"], extrusion={"profile": {"type": "rectangle", "x": 600, "y": 300}, "depth": 600,
                                              "position": {"origin": [5000, 0, 1500]}})
            s = w.finish()
        self.assertEqual(s["openings"], 3)
        self.assertEqual(s["elements"], 7)  # wall, door, window, slab, column, beam, sofa
        self.assertEqual(s["spaces"], 1)
        with ifcnext.open(p) as m:
            self.assertEqual(m.count(types=["IfcDoor", "IfcWindow"]), 2)
            rec = next(m.elements(types=["IfcWall"], select=["Qto_WallBaseQuantities.NetSideArea", "Pset_WallCommon.IsExternal"]))
            self.assertAlmostEqual(rec["Qto_WallBaseQuantities.NetSideArea"], 18 - 0.9 * 2.1 - 1.5 * 1.2, places=6)  # computed when the wall was written
            self.assertIs(rec["Pset_WallCommon.IsExternal"], True)

    def test_create_in_one_call(self):
        p = self.path("one.ifc")
        r = ifcnext.create(p, [{"op": "storey", "name": "L1"}, {"op": "slab", "rect": [0, 0, 4, 3], "thickness": 0.2}], project="P")
        self.assertEqual(r["summary"]["elements"], 1)
        with ifcnext.open(p) as m:
            self.assertEqual(m.count(types=["IfcSlab"]), 1)
        with self.assertRaises(ifcnext.Error) as cm:
            ifcnext.create(self.path("bad.ifc"), [{"op": "wall", "start": [0, 0]}])
        self.assertIn("ops[0] (wall)", cm.exception.message)
        self.assertFalse(os.path.exists(self.path("bad.ifc")))

    def test_merge(self):
        ops = [{"op": "storey", "name": "L1"}, {"op": "slab", "rect": [0, 0, 4, 3], "thickness": 0.2}]
        a, b, out = self.path("a.ifc"), self.path("b.ifc"), self.path("ab.ifc")
        ifcnext.create(a, ops, units="m")
        ifcnext.create(b, ops, units="ft")
        r = ifcnext.merge([a, b], out)
        self.assertEqual([j["name"] for j in r["models"][1]["joined"]][-1], "L1")
        self.assertTrue(r["models"][1]["converted"])
        with ifcnext.open(out) as m:
            self.assertEqual((m.count(types=["IfcSlab"]), m.count(types=["IfcBuildingStorey"])), (2, 1))
        with self.assertRaises(ifcnext.Error) as cm:
            ifcnext.merge([a, b], out)
        self.assertEqual(cm.exception.code, "exists")

    def test_editor(self):
        p, out = self.path("src.ifc"), self.path("edited.ifc")
        r = ifcnext.create(p, [
            {"op": "storey", "name": "L1"},
            {"op": "wall", "name": "W1", "start": [0, 0], "end": [5, 0], "thickness": 0.2, "height": 3,
             "openings": [{"offset": 1, "width": 0.9, "height": 2.1}]},
            {"op": "slab", "name": "S1", "rect": [0, 0, 5, 4], "thickness": 0.2}])
        wall, slab = r["results"][1]["id"], r["results"][2]["id"]
        with ifcnext.Editor(p) as e:
            self.assertEqual(e.description["kind"], "editor")
            e.set_attributes(slab, {"Name": "Floor", "Tag": "S-01"})
            e.set_properties(slab, "Custom", {"Code": "A", "Weight": 12.5})
            e.set_quantity(slab, "Qto_Custom", "Things", 7, kind="count")
            brick = e.set_material(slab, "Brick")
            self.assertEqual((brick["elements"], brick["created"]), ([slab], True))
            self.assertIsNone(e.set_material([slab], None)["material"])
            self.assertEqual(e.set_map_position("EPSG:25832", 691000.5, 5334000.25, 512, 90)["crs"], "EPSG:25832")
            self.assertEqual(e.set_material([slab], "Brick"), {"elements": [slab], "material": brick["material"], "created": False})
            self.assertEqual(len(e.delete([wall])["deleted"]), 3)
            self.assertGreaterEqual(e.remove_unused()["types"]["IFCEXTRUDEDAREASOLID"], 1)
            w2 = e.wall([0, 4], [5, 4], thickness=0.2, height=3, storey="L1", name="W2")["id"]
            self.assertIsNone(e.get([wall])[0])
            self.assertGreater(e.status()["added"], 0)
            with self.assertRaises(ifcnext.Error) as cm:
                e.delete(wall)
            self.assertEqual(cm.exception.code, "not_found")
            self.assertIsNone(e.get_entity(wall))  # deleted
            self.assertEqual(e.get_entity(w2)["type"], "IFCWALL")  # added, not saved yet
            self.assertEqual(e.get_entity(slab)["args"][2], "Floor")  # as edited
            e.save(out)
            with self.assertRaises(ifcnext.Error) as cm:
                e.save(out)
            self.assertEqual(cm.exception.code, "exists")
        with ifcnext.open(out) as m:
            self.assertEqual(m.count(types=["IfcDoor", "IfcOpeningElement"]), 0)
            rec = next(m.elements(types=["IfcSlab"], select=["name", "tag", "Custom.Code", "Custom.Weight"]))
            self.assertEqual(rec, {"name": "Floor", "tag": "S-01", "Custom.Code": "A", "Custom.Weight": 12.5})
            self.assertEqual(m.get([w2])[0]["type"], "IFCWALL")
        # one call, in place
        r = ifcnext.edit(out, [{"op": "set_attribute", "id": slab, "attribute": "Description", "value": "x"}])
        self.assertEqual(r["saved"]["changed"], 1)
        with self.assertRaises(ifcnext.Error) as cm:
            ifcnext.edit(out, [{"op": "delete_element", "id": 999999}])
        self.assertIn("ops[0] (delete_element)", cm.exception.message)

    def test_errors_and_close(self):
        w = ifcnext.Writer(self.path("e.ifc"))
        with self.assertRaises(ifcnext.Error) as cm:
            w.wall([0, 0], [0, 0], thickness=0.2, height=3)
        self.assertEqual(cm.exception.code, "bad_request")
        w.close()  # finishes the file
        w.close()  # idempotent
        with ifcnext.open(self.path("e.ifc")) as m:
            self.assertGreater(m.info()["entities"], 0)

    def test_none_removes_property_quantity_attribute(self):
        p = self.path("nulls.ifc")
        r = ifcnext.create(p, [{"op": "storey", "name": "L1"}, {"op": "slab", "name": "S1", "rect": [0, 0, 5, 4], "thickness": 0.2}])
        slab = r["results"][1]["id"]
        with ifcnext.Editor(p) as e:
            e.set_property(slab, "Custom", "Code", "A")
            e.set_property(slab, "Custom", "Keep", "B")
            e.set_quantity(slab, "Qto_Custom", "Things", 7, kind="count")
            e.set_attribute(slab, "Description", "d")
            e.save(overwrite=True)
        with ifcnext.open(p) as m:
            self.assertEqual(next(m.elements(types=["IfcSlab"], select=["Custom.Code"]))["Custom.Code"], "A")
        with ifcnext.Editor(p) as e:
            e.set_property(slab, "Custom", "Code", None)  # None removes the property
            e.set_quantity(slab, "Qto_Custom", "Things", None)
            e.set_attribute(slab, "Description", None)  # None clears it
            self.assertIsNone(e.get_entity(slab)["args"][3])
            e.save(overwrite=True)
        with ifcnext.open(p) as m:
            self.assertEqual(m.count(types=["IfcSlab"], where=["Custom.Code?"]), 0)
            self.assertEqual(m.count(types=["IfcSlab"], where=["Custom.Keep?"]), 1)
            self.assertEqual(m.count(types=["IfcSlab"], where=["Qto_Custom.Things?"]), 0)

    def test_exception_in_with_block_publishes_no_file(self):
        p = self.path("partial.ifc")
        with self.assertRaises(RuntimeError):
            with ifcnext.Writer(p) as w:
                w.storey("L1")
                raise RuntimeError("caller failed mid-export")
        self.assertFalse(os.path.exists(p))
        self.assertIsNone(w._h)  # released

    def test_garbage_collected_writer_publishes_no_file(self):
        p = self.path("gc.ifc")

        def build():
            w = ifcnext.Writer(p)
            w.storey("L1")
            raise RuntimeError("caller failed mid-export")

        with self.assertRaises(RuntimeError):
            build()
        gc.collect()
        self.assertFalse(os.path.exists(p))

    def test_abort(self):
        p = self.path("aborted.ifc")
        w = ifcnext.Writer(p)
        w.storey("L1")
        w.abort()
        with self.assertRaises(ifcnext.Error) as cm:
            w.storey("L2")
        self.assertEqual(cm.exception.code, "closed")
        w.close()  # no-op
        self.assertFalse(os.path.exists(p))


class WriterCloseErrors(unittest.TestCase):
    """close() (and leaving a with block) raises when the file cannot be finished."""

    def setUp(self):
        self.dir = tempfile.mkdtemp(prefix="ifcnext_py_close_")

    def failing_writer(self, fail):
        w = ifcnext.Writer(os.path.join(self.dir, "f.ifc"), overwrite=True)
        call = w.call

        def patched(op, *a, **kw):
            return fail() if op == "finish" else call(op, *a, **kw)

        w.call = patched
        return w

    @staticmethod
    def raise_io():
        raise ifcnext.Error("io", "disk full")

    @staticmethod
    def error_reply():
        return {"error": {"code": "io", "message": "disk full"}}

    def test_close_raises_and_releases(self):
        for fail in (self.raise_io, self.error_reply):
            w = self.failing_writer(fail)
            with self.assertRaises(ifcnext.Error) as cm:
                w.close()
            self.assertEqual(cm.exception.code, "io")
            self.assertIsNone(w._h)  # released anyway
            self.assertIsNone(w.summary)
            w.close()  # a second close is a no-op

    def test_with_block_raises(self):
        with self.assertRaises(ifcnext.Error) as cm:
            with self.failing_writer(self.raise_io):
                pass
        self.assertEqual(cm.exception.code, "io")

    def test_with_block_keeps_its_own_exception(self):
        with self.assertRaises(KeyError):
            with self.failing_writer(self.raise_io):
                raise KeyError("body")


class Loading(unittest.TestCase):
    def test_musl_without_packaged_library_is_refused(self):
        import unittest.mock as mock

        with mock.patch.dict(os.environ, {}, clear=False), mock.patch.object(ifcnext, "_rid", return_value="linux-musl-x64"):
            os.environ.pop("IFCNEXT_LIB", None)
            with self.assertRaises(OSError) as cm:
                ifcnext._load()
        self.assertIn("musl", str(cm.exception))

    def test_no_fallback_to_the_current_directory(self):
        import unittest.mock as mock

        with mock.patch.dict(os.environ, {}, clear=False), mock.patch.object(ifcnext.os.path, "isfile", return_value=False), \
                mock.patch.object(ifcnext.C, "CDLL") as cdll:
            os.environ.pop("IFCNEXT_LIB", None)
            with self.assertRaises(OSError) as cm:
                ifcnext._load()
        cdll.assert_not_called()  # no bare-name load through the loader search path
        self.assertIn("IFCNEXT_LIB", str(cm.exception))


import threading  # noqa: E402


class Threads(unittest.TestCase):
    """close() racing calls and streams on other threads (once a use-after-free)."""

    def _big(self, n=3000):
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d, True)
        p = os.path.join(d, "big.ifc")
        with open(p, "w") as f:
            f.write("ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC4'));ENDSEC;\nDATA;\n")
            for i in range(1, n + 1):
                f.write(f"#{i}=IFCWALL('0aS3BCk291UvhgP2a6eflL',$,'W{i}',$,$,$,$,$,$);\n")
            f.write("ENDSEC;\nEND-ISO-10303-21;\n")
        return p

    def test_close_while_calls_run(self):
        for _ in range(10):
            m = ifcnext.open(FIXTURE)
            errors = []

            def work():
                try:
                    while True:
                        m.tree()
                        m.count()
                except ifcnext.Error as e:
                    if e.code != "closed":
                        errors.append(e)

            ts = [threading.Thread(target=work) for _ in range(3)]
            [t.start() for t in ts]
            m.close()
            [t.join() for t in ts]
            self.assertEqual(errors, [])
            with self.assertRaises(ifcnext.Error) as cm:
                m.info()
            self.assertEqual(cm.exception.code, "closed")

    def test_threads_share_a_stream(self):
        p = self._big()
        with ifcnext.open(p) as m:
            for _ in range(3):
                s = m.stream_raw("entities")
                n = [0, 0]

                def read(i):
                    for _ in s:
                        n[i] += 1

                ts = [threading.Thread(target=read, args=(i,)) for i in range(2)]
                [t.start() for t in ts]
                [t.join() for t in ts]
                self.assertEqual(sum(n), 3000)  # every record exactly once

    def test_batches_change_no_record(self):
        # records come several to a call: the same ones in the same order
        with ifcnext.open(self._big()) as m:
            one = list(m.stream("entities", batch=1))
            self.assertEqual(len(one), 3000)
            for n in (None, 2, 7, 100000):
                self.assertEqual(list(m.stream("entities", batch=n)), one)
            with self.assertRaises(ifcnext.Error) as cm:
                m.stream("entities", batch=0)
            self.assertEqual(cm.exception.code, "bad_request")

    def test_a_closed_stream_gives_no_records_read_ahead(self):
        with ifcnext.open(self._big()) as m:
            s = m.stream_raw("entities")
            for _ in range(10):
                next(s)
            s.close()
            self.assertEqual(list(s), [])

    def test_close_a_stream_while_it_is_read(self):
        p = self._big()
        with ifcnext.open(p) as m:
            for _ in range(5):
                s = m.stream_raw("entities")
                t = threading.Thread(target=lambda: sum(1 for _ in s))
                t.start()
                for _ in range(50):
                    s.close()
                t.join()
                self.assertEqual(list(s), [])  # closed: the iteration is over

    def test_bytes_and_pathlike_paths(self):
        import pathlib

        for p in (os.fsencode(FIXTURE), pathlib.Path(FIXTURE)):
            with ifcnext.open(p) as m:
                self.assertEqual(m.count(types=["IfcSlab"]), 1)

    def test_failed_stream_load_says_so(self):
        with self.assertRaises(ifcnext.Error):
            ifcnext.open_bytes(b"hello world")
        m = ifcnext.Model.__new__(ifcnext.Model)
        ifcnext.Handle.__init__(m, b'{"op":"open.stream"}')
        try:
            m.call("append", b"hello world")
            with self.assertRaises(ifcnext.Error):
                m.call("finish")
            with self.assertRaises(ifcnext.Error) as cm:
                m.info()
            self.assertIn("loading the model failed", cm.exception.message)
        finally:
            m.close()

