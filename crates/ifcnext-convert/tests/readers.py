"""Check ifcnext-convert outputs with independent readers.

    python crates/ifcnext-convert/tests/readers.py OUT_DIR STEM [--triangles N]

reads OUT_DIR/STEM.{csv,tsv,json,ndjson,xlsx,sqlite,parquet,duckdb,xer,obj,stl,glb,gltf,usda}
(the files that exist) with the libraries other programs use, and checks that
they agree with each other: the same elements, the same properties, the same
triangles. Needs: pyarrow, duckdb, openpyxl, usd-core, pygltflib (pip install).
Exit code 1 when a check fails. Run Python in UTF-8 mode (`python -X utf8`):
pygltflib opens .gltf files with the system code page otherwise.
"""

import csv
import json
import os
import sqlite3
import struct
import sys

failures = []


def check(cond, what):
    if not cond:
        failures.append(what)
        print("  FAIL", what)


def norm(v):
    """A cell as text, the way CSV writes it."""
    if v is None:
        return ""
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, float):
        if v == int(v) and abs(v) < 1e15:
            return str(int(v))
        return repr(v)
    return str(v)


def num_or_text(s):
    try:
        f = float(s)
        return norm(f)
    except ValueError:
        return s


def main():
    out, stem = sys.argv[1], sys.argv[2]
    tri = None
    if "--triangles" in sys.argv:
        tri = int(sys.argv[sys.argv.index("--triangles") + 1])
    p = lambda ext: os.path.join(out, f"{stem}.{ext}")
    have = lambda ext: os.path.exists(p(ext))

    # ---------------------------------------------------------------- CSV: the reference
    ref = None
    if have("csv"):
        with open(p("csv"), newline="", encoding="utf-8") as f:
            rows = list(csv.reader(f))
        header, body = rows[0], rows[1:]
        ref = {"header": header, "rows": body, "by_id": {r[0]: r for r in body}}
        print(f"csv: {len(body)} rows, {len(header)} columns")
        check(header[:3] == ["id", "type", "guid"], "csv header starts id,type,guid")
        check(all(len(r) == len(header) for r in body), "csv rows have as many cells as the header")

    if have("tsv") and ref:
        with open(p("tsv"), encoding="utf-8") as f:
            lines = f.read().split("\n")
        lines = [l for l in lines if l]
        check(len(lines) - 1 == len(ref["rows"]), "tsv row count = csv")
        unesc = lambda s: s.replace("\\t", "\t").replace("\\n", "\n").replace("\\r", "\r").replace("\\\\", "\\")
        for line, r in zip(lines[1:], ref["rows"]):
            check([unesc(c) for c in line.split("\t")] == r, f"tsv row = csv row {r[0]}")
        print(f"tsv: {len(lines) - 1} rows")

    if have("json"):
        data = json.load(open(p("json"), encoding="utf-8"))
        print(f"json: {len(data)} records")
        if ref:
            check(len(data) == len(ref["rows"]), "json records = csv rows")
            check([str(d["id"]) for d in data] == [r[0] for r in ref["rows"]], "json ids = csv ids")
            # every property column of the CSV is the record's props value
            props = [h for h in ref["header"] if "." in h]
            for d in data:
                row = ref["by_id"][str(d["id"])]
                for h in props:
                    ps, pn = h.split(".", 1)
                    v = d.get("props", {}).get(ps, {}).get(pn)
                    cell = row[ref["header"].index(h)]
                    check(norm(v) == cell or (isinstance(v, (dict, list)) and json.loads(cell) == v), f"json {d['id']} {h}: {v!r} vs csv {cell!r}")
    if have("ndjson"):
        lines = [json.loads(l) for l in open(p("ndjson"), encoding="utf-8") if l.strip()]
        print(f"ndjson: {len(lines)} records")
        if have("json"):
            check(lines == json.load(open(p("json"), encoding="utf-8")), "ndjson = json")

    # ---------------------------------------------------------------- SQLite
    props_count = None
    if have("sqlite"):
        db = sqlite3.connect(p("sqlite"))
        ic = db.execute("PRAGMA integrity_check").fetchall()
        check(ic == [("ok",)], f"sqlite integrity_check: {ic[:5]}")
        tables = [r[0] for r in db.execute("SELECT name FROM sqlite_master WHERE type='table' ORDER BY rowid")]
        counts = {t: db.execute(f'SELECT count(*) FROM "{t}"').fetchone()[0] for t in tables}
        print(f"sqlite: {counts} integrity={ic[0][0]}")
        if ref and "elements" in counts:
            check(counts["elements"] == len(ref["rows"]), "sqlite elements = csv rows")
            cols = [r[1] for r in db.execute("PRAGMA table_info(elements)")]
            for row in db.execute("SELECT * FROM elements"):
                r = ref["by_id"].get(str(row[0]))
                check(r is not None, f"sqlite id {row[0]} in csv")
                if r:
                    for c, v in zip(cols, row):
                        check(norm(v) == r[ref["header"].index(c)], f"sqlite {row[0]}.{c}: {v!r} vs {r[ref['header'].index(c)]!r}")
            # an id lookup uses the primary key
            plan = " ".join(str(x) for x in db.execute("EXPLAIN QUERY PLAN SELECT * FROM elements WHERE id = 1").fetchall())
            check("INTEGER PRIMARY KEY" in plan or "rowid" in plan.lower(), f"sqlite id is the primary key: {plan}")
        if "properties" in counts:
            props_count = counts["properties"]
            # the properties are the wide CSV columns, one row per non-empty cell
            if ref:
                # a property that is there without a value is a row with value NULL
                n = sum(1 for r in ref["rows"] for h, c in zip(ref["header"], r) if "." in h and c != "")
                valued = db.execute("SELECT count(*) FROM properties WHERE value IS NOT NULL AND value != ''").fetchone()[0]
                check(n == valued, f"sqlite properties with a value ({valued}) = non-empty csv property cells ({n})")
                for eid, ps, name, value, number in db.execute("SELECT element_id, pset, name, value, number FROM properties WHERE value IS NOT NULL"):
                    cell = ref["by_id"][str(eid)][ref["header"].index(f"{ps}.{name}")]
                    check(num_or_text(value) == num_or_text(cell), f"sqlite property {eid} {ps}.{name}: {value!r} vs {cell!r}")
                    if number is not None:
                        check(abs(number - float(value)) < 1e-9 * max(1, abs(number)), f"sqlite number = value {eid} {ps}.{name}")
        db.close()

    # ---------------------------------------------------------------- Parquet (pyarrow and DuckDB)
    if have("parquet"):
        import pyarrow.parquet as pq
        import duckdb

        t = pq.read_table(p("parquet"))
        print(f"parquet (pyarrow): {t.num_rows} rows, {t.num_columns} columns, {pq.ParquetFile(p('parquet')).metadata.num_row_groups} row groups")
        meta = pq.ParquetFile(p("parquet")).schema_arrow.metadata or {}
        check(meta.get(b"ifcnext.table") == b"elements", "parquet metadata names the table")
        if ref:
            check(t.column_names == ref["header"], "parquet columns = csv header")
            check(t.num_rows == len(ref["rows"]), "parquet rows = csv rows")
            d = t.to_pylist()
            for rec in d:
                r = ref["by_id"][str(rec["id"])]
                for k, v in rec.items():
                    check(norm(v) == r[ref["header"].index(k)], f"parquet {rec['id']}.{k}: {v!r} vs {r[ref['header'].index(k)]!r}")
        n = duckdb.connect().execute(f"SELECT count(*) FROM read_parquet('{p('parquet').replace(os.sep, '/')}')").fetchone()[0]
        check(n == t.num_rows, "duckdb reads the parquet rows")
        print(f"parquet (duckdb): {n} rows")

    if have("duckdb"):
        import duckdb

        con = duckdb.connect(p("duckdb"), read_only=True)
        tables = [r[0] for r in con.execute("SELECT table_name FROM information_schema.tables ORDER BY table_name").fetchall()]
        counts = {t: con.execute(f'SELECT count(*) FROM "{t}"').fetchone()[0] for t in tables}
        print(f"duckdb: {counts}")
        if ref:
            check(counts.get("elements") == len(ref["rows"]), "duckdb elements = csv rows")
        if props_count is not None:
            check(counts.get("properties") == props_count, "duckdb properties = sqlite properties")
        con.close()

    # ---------------------------------------------------------------- Excel
    if have("xlsx"):
        import openpyxl

        wb = openpyxl.load_workbook(p("xlsx"))
        print(f"xlsx: sheets {wb.sheetnames}")
        ws = wb["elements"]
        rows = list(ws.iter_rows(values_only=True))
        check(ws.freeze_panes == "A2", "xlsx header row is frozen")
        check(ws["A1"].font.b, "xlsx header is bold")
        check(ws.auto_filter.ref is not None, "xlsx header has a filter")
        if ref:
            check([norm(c) for c in rows[0]] == ref["header"], "xlsx elements header = csv header")
            check(len(rows) - 1 == len(ref["rows"]), "xlsx elements rows = csv rows")
            for xr, r in zip(rows[1:], ref["rows"]):
                check([norm(c) for c in xr] == r, f"xlsx row {r[0]} = csv row")
        if props_count is not None and "properties" in wb.sheetnames:
            check(wb["properties"].max_row - 1 == props_count, "xlsx properties = sqlite properties")

    # ---------------------------------------------------------------- geometry
    tris = {}
    if have("obj"):
        n_f = sum(1 for l in open(p("obj"), encoding="utf-8") if l.startswith("f "))
        tris["obj"] = n_f
        mtl = open(p("mtl"), encoding="utf-8").read() if have("mtl") else ""
        used = {l.split()[1] for l in open(p("obj"), encoding="utf-8") if l.startswith("usemtl")}
        defined = {l.split()[1] for l in mtl.splitlines() if l.startswith("newmtl")}
        check(used <= defined, "obj materials are in the mtl")
    if have("stl"):
        b = open(p("stl"), "rb").read()
        n = struct.unpack("<I", b[80:84])[0]
        check(len(b) == 84 + 50 * n, "stl size = 84 + 50 * triangles")
        tris["stl"] = n
    for ext in ("glb", "gltf"):
        if have(ext):
            from pygltflib import GLTF2

            g = GLTF2().load(p(ext))
            n = 0
            for mesh in g.meshes:
                for prim in mesh.primitives:
                    n += g.accessors[prim.indices].count // 3
                    acc = g.accessors[prim.attributes.POSITION]
                    check(acc.min is not None and acc.max is not None, f"{ext} positions have bounds")
            blob = g.binary_blob() if ext == "glb" else None
            if ext == "gltf" and g.buffers:
                uri = g.buffers[0].uri
                if uri and not uri.startswith("data:"):
                    blob = open(os.path.join(out, uri), "rb").read()
            if g.buffers:
                check(blob is not None and len(blob) >= g.buffers[0].byteLength, f"{ext} buffer holds byteLength bytes")
                for v in g.bufferViews:
                    check(v.byteOffset + v.byteLength <= g.buffers[0].byteLength, f"{ext} buffer view inside the buffer")
            check(all(n.extras.get("id") for n in g.nodes), f"{ext} nodes carry the STEP id")
            tris[ext] = n
    if have("usda"):
        from pxr import Usd, UsdGeom

        st = Usd.Stage.Open(p("usda"))
        check(st is not None, "usda opens")
        check(UsdGeom.GetStageUpAxis(st) in ("Z", "Y"), "usda up axis")
        check(st.GetDefaultPrim().GetPath().pathString == "/Model", "usda default prim")
        n = 0
        for prim in st.Traverse():
            if prim.IsA(UsdGeom.Mesh):
                m = UsdGeom.Mesh(prim)
                counts = m.GetFaceVertexCountsAttr().Get()
                idx = m.GetFaceVertexIndicesAttr().Get()
                pts = m.GetPointsAttr().Get()
                check(sum(counts) == len(idx) and max(idx) < len(pts), f"usda mesh {prim.GetPath()} indices in range")
                n += len(counts)
        xf = [x for x in st.Traverse() if x.GetAttribute("ifc:globalId")]
        check(len(xf) > 0, "usda products carry ifc:globalId")
        tris["usda"] = n
    if tris:
        print(f"triangles: {tris}")
        check(len(set(tris.values())) == 1, f"every geometry format has the same triangles: {tris}")
        if tri is not None:
            check(set(tris.values()) == {tri}, f"triangles = {tri}")

    # ---------------------------------------------------------------- XER
    if have("xer"):
        text = open(p("xer"), encoding="utf-8").read().splitlines()
        check(text[0].startswith("ERMHDR\t"), "xer starts with ERMHDR")
        check(text[-1] == "%E", "xer ends with %E")
        tables, cur, fields = {}, None, None
        for l in text[1:-1]:
            k, *rest = l.split("\t")
            if k == "%T":
                cur = rest[0]
                tables[cur] = []
            elif k == "%F":
                fields = rest
            elif k == "%R":
                check(len(rest) == len(fields), f"xer {cur} record has as many values as fields")
                tables[cur].append(dict(zip(fields, rest)))
        print(f"xer: { {k: len(v) for k, v in tables.items()} }")
        wbs = {w["wbs_id"] for w in tables.get("PROJWBS", [])}
        check(sum(1 for w in tables["PROJWBS"] if w["proj_node_flag"] == "Y") == 1, "xer has one project WBS node")
        for w in tables["PROJWBS"]:
            check(w["parent_wbs_id"] == "" or w["parent_wbs_id"] in wbs, "xer WBS parents exist")
        tasks = {t["task_id"] for t in tables["TASK"]}
        for t in tables["TASK"]:
            check(t["wbs_id"] in wbs, "xer task WBS exists")
            check(t["early_start_date"] <= t["early_end_date"], f"xer task {t['task_code']} starts before it ends")
        for r in tables.get("TASKPRED", []):
            check(r["task_id"] in tasks and r["pred_task_id"] in tasks, "xer relationship ends exist")

    if failures:
        print(f"{len(failures)} checks failed")
        sys.exit(1)
    print("all checks passed")


if __name__ == "__main__":
    main()
