"""Smoke test shared in spirit by every binding (see bindings/README.md).

usage: IFCNEXT_LIB=<path to library> python smoke_test.py <fixture.ifc>
"""
import os
import sys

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
    try:
        ifcnext.open(path + ".missing")
        check(False, "missing file opened")
    except ifcnext.Error as e:
        check(e.code in ("io", "ifc"), f"open error code {e.code}")
    print(f"PASS python: {info['entities']} entities, elements={[r['id'] for r in recs]}")


if __name__ == "__main__":
    main(sys.argv[1])
