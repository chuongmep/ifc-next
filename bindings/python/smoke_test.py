"""Smoke test shared in spirit by every binding (see bindings/README.md).

usage: IFCNEXT_LIB=<path to library> python smoke_test.py <fixture.ifc>
"""
import os
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import ifcnext  # noqa: E402


def check(cond, what):
    if not cond:
        raise AssertionError(what)


def main(path):
    check(ifcnext.version()["abi"] == 1, "version.abi")
    with ifcnext.open(path) as m:
        info = m.info()
        check(info["schema"] == "IFC4", "info.schema")
        check(info["entities"] == m.description["entities"] > 0, "info.entities")
        check(m.count(types=["IfcWall"]) == 1, "count IfcWall")
        wall = m.get([100])[0]
        check(wall["type"] == "IFCWALL" and wall["args"][2] == "Wall 'A'", f"get 100: {wall}")
        recs = list(m.elements(types=["IfcWall", "IfcSlab"], select=["id", "name"]))
        check(sorted(r["id"] for r in recs) == [100, 300], f"elements: {recs}")
        try:
            list(m.elements(where=["bad"]))
            check(False, "bad filter accepted")
        except ifcnext.Error as e:
            check(e.code == "bad_request", f"error code {e.code}")
        rep = m.clash([{"kind": "hard"}])
        check(rep["units"] == "m" and rep["models"] == ["wall_opening"] and rep["elements"] == 2, f"clash: {rep}")
        check(len(rep["tests"]) == 1 and rep["tests"][0]["count"] == 0, f"clash tests: {rep['tests']}")
    rep = ifcnext.clash([{"path": path, "name": "a"}, {"path": path, "name": "b"}], [{"kind": "duplicate"}])
    check(rep["models"] == ["a", "b"] and rep["elements"] == 4, f"static clash: {rep}")
    t = rep["tests"][0]
    check(t["count"] == 2, f"duplicates: {t['count']}")
    c = t["clashes"][0]
    check(c["a"]["model"] == "a" and c["b"]["model"] == "b", f"clash models: {c}")
    check(c["a"]["guid"] == "0aS3BCk291UvhgP2a6eflL", f"clash guid: {c}")
    check(c["key"] == "0aS3BCk291UvhgP2a6eflL|0aS3BCk291UvhgP2a6eflL" and c["distance"] == 0, f"clash key: {c}")
    try:
        ifcnext.open(path + ".missing")
        check(False, "missing file opened")
    except ifcnext.Error as e:
        check(e.code in ("io", "ifc"), f"open error code {e.code}")
    edited = edit_round_trip()
    from_bytes = bytes_and_stream(path)
    print(f"PASS python: edit ok ({edited}), {from_bytes}, {info['entities']} entities, elements={[r['id'] for r in recs]}")


def bytes_and_stream(path):
    """open_bytes / open_stream: plain and gzip, from memory, a file object and pieces."""
    import gzip
    import io

    data = open(path, "rb").read()
    packed = gzip.compress(data)
    opened = [
        ifcnext.open_bytes(data, name="mem://model.ifc"),
        ifcnext.open_bytes(packed),
        ifcnext.open_stream(io.BytesIO(data), size=len(data), chunk_size=7),
        ifcnext.open_stream(io.BytesIO(packed), chunk_size=3),
        ifcnext.open_stream(data[i:i + 5] for i in range(0, len(data), 5)),
    ]
    for m in opened:
        with m:
            check(m.count(types=["IfcWall"]) == 1, "stream count IfcWall")
            check(m.get([100])[0]["args"][2] == "Wall 'A'", "stream get 100")
    check(opened[0].description["path"] == "mem://model.ifc", f"name: {opened[0].description}")
    try:
        ifcnext.open_bytes(packed[: len(packed) // 2])
        check(False, "cut gzip opened")
    except ifcnext.Error as e:
        check(e.code == "ifc", f"cut gzip code {e.code}")
    return f"bytes ok ({len(opened)} ways)"


def edit_round_trip():
    """create -> Editor (property, rename, delete, add wall) -> save -> reopen."""
    d = tempfile.mkdtemp()
    src, out = os.path.join(d, "src.ifc"), os.path.join(d, "out.ifc")
    r = ifcnext.create(src, [
        {"op": "storey", "name": "L1"},
        {"op": "wall", "name": "W1", "start": [0, 0], "end": [5, 0], "thickness": 0.2, "height": 3,
         "openings": [{"offset": 1, "width": 0.9, "height": 2.1}]},
        {"op": "slab", "name": "S1", "rect": [0, 0, 5, 4], "thickness": 0.2}])
    wall, slab = r["results"][1]["id"], r["results"][2]["id"]
    with ifcnext.Editor(src) as e:
        e.set_property(slab, "Pset_SlabCommon", "IsExternal", True)
        e.set_attribute(slab, "Name", "Floor")
        check(len(e.delete(wall)["deleted"]) == 3, "delete wall+opening+door")
        e.wall([0, 4], [5, 4], thickness=0.2, height=3, storey="L1", name="W2")
        e.save(out)
    with ifcnext.open(out) as m:
        check(m.count(types=["IfcDoor"]) == 0, "door deleted")
        walls = list(m.elements(types=["IfcWall"], select=["name"]))
        check([w["name"] for w in walls] == ["W2"], f"walls: {walls}")
        check(m.get([slab])[0]["args"][2] == "Floor", "renamed")
        check(m.count(types=["IfcSlab"], where=["Pset_SlabCommon.IsExternal=true"]) == 1, "property")
    return "W2"


if __name__ == "__main__":
    main(sys.argv[1])
