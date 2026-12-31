//! Every format on the test models, the options, and the edge cases of each
//! writer. Files are read back with small readers written here; for checks with
//! the libraries other programs use (sqlite3, pyarrow, DuckDB, openpyxl, USD,
//! pygltflib), set `IFCNEXT_CONVERT_READERS` to a Python that has them: the
//! `readers_agree` test then runs `tests/readers.py` on the outputs.
//! `IFCNEXT_DUCKDB` (a duckdb program) adds the DuckDB checks. CI sets
//! `IFCNEXT_CONVERT_REQUIRE=readers,duckdb`, so a missing one fails instead of skipping.

use ifcnext::Model;
use ifcnext_convert::{convert_bytes, convert_file, Activities, ErrorKind, Format, Options, Report, Table, FORMATS};
use serde_json::Value as Json;
use std::path::{Path, PathBuf};

fn data(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../ifcnext-core/tests/data").join(name)
}

/// A fresh, empty folder for one test's outputs.
fn scratch(test: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ifcnext-convert-{}-{test}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn wall() -> Model {
    Model::open(data("wall_opening.ifc")).unwrap()
}

/// An IFC4 file with these DATA lines after a project, units and a storey.
fn ifc(extra: &str) -> Model {
    let head = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('ViewDefinition [ReferenceView]'),'2;1');\nFILE_NAME('t.ifc','2024-01-01T00:00:00',('a'),('b'),'c','d','');\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
#1=IFCPROJECT('0000000000000000000001',$,'Tower',$,$,$,$,$,#10);\n#10=IFCUNITASSIGNMENT((#11));\n#11=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
#2=IFCBUILDINGSTOREY('0000000000000000000002',$,'Level 1',$,$,$,$,$,.ELEMENT.,0.);\n#3=IFCRELAGGREGATES('0000000000000000000003',$,$,$,#1,(#2));\n";
    Model::from_bytes(format!("{head}{extra}ENDSEC;\nEND-ISO-10303-21;\n").into_bytes()).unwrap()
}

fn opts() -> Options {
    Options { overwrite: true, ..Options::default() }
}

fn csv_rows(s: &str) -> Vec<Vec<String>> {
    // RFC 4180 reader
    let mut rows = vec![];
    let mut row = vec![];
    let mut cell = String::new();
    let mut q = false;
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match (q, c) {
            (true, '"') if it.peek() == Some(&'"') => {
                it.next();
                cell.push('"');
            }
            (true, '"') => q = false,
            (true, c) => cell.push(c),
            (false, '"') => q = true,
            (false, ',') => row.push(std::mem::take(&mut cell)),
            (false, '\r') => {}
            (false, '\n') => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            (false, c) => cell.push(c),
        }
    }
    rows
}

#[test]
fn every_format_writes_and_reports() {
    let d = scratch("every");
    let m = wall();
    for i in FORMATS {
        if i.format == Format::Duckdb {
            continue; // needs the duckdb program: see duckdb_*
        }
        let path = d.join(format!("wall.{}", i.extensions[0]));
        // the model has no work schedule: XER gets one activity per element
        let r = convert_file(&m, &path, &Options { activities: Activities::Elements, ..opts() }).unwrap_or_else(|e| panic!("{}: {e}", i.name));
        assert_eq!(r.format, i.format);
        assert_eq!(r.files[0], path, "{}", i.name);
        let on_disk: u64 = r.files.iter().map(|f| std::fs::metadata(f).unwrap().len()).sum();
        assert_eq!(r.bytes, on_disk, "{}", i.name);
        match i.kind {
            ifcnext_convert::Kind::Geometry => {
                let g = r.geometry.as_ref().unwrap();
                assert_eq!((g.products, g.triangles, g.failed.len()), (2, 44, 0), "{}", i.name);
            }
            _ => assert!(!r.tables.is_empty(), "{}", i.name),
        }
        // no temporary file is left behind
        let left: Vec<_> = std::fs::read_dir(&d).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.ends_with(".tmp")).collect();
        assert!(left.is_empty(), "{}: {left:?}", i.name);
    }
}

#[test]
fn bytes_equal_the_file() {
    let d = scratch("bytes");
    let m = wall();
    for i in FORMATS.iter().filter(|i| i.bytes) {
        let o = Options { format: Some(i.format), activities: Activities::Elements, ..opts() };
        let (bytes, r) = convert_bytes(&m, &o).unwrap_or_else(|e| panic!("{}: {e}", i.name));
        assert!(r.files.is_empty());
        assert_eq!(r.bytes as usize, bytes.len());
        if matches!(i.format, Format::Xer | Format::Gltf) {
            continue; // the XER names the export date; a .gltf on disk has its buffer in a .bin
        }
        let path = d.join(format!("x.{}", i.extensions[0]));
        convert_file(&m, &path, &opts()).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), bytes, "{}", i.name);
    }
    for f in [Format::Obj, Format::Duckdb] {
        let e = convert_bytes(&m, &Options { format: Some(f), ..opts() }).unwrap_err();
        assert_eq!(e.kind, ErrorKind::Option, "{f:?}");
    }
    assert_eq!(convert_bytes(&m, &opts()).unwrap_err().kind, ErrorKind::Option); // no format
}

#[test]
fn csv_holds_the_wide_elements_table() {
    let (b, r) = convert_bytes(&wall(), &Options { format: Some(Format::Csv), ..opts() }).unwrap();
    let rows = csv_rows(&String::from_utf8(b).unwrap());
    let h = &rows[0];
    assert_eq!(&h[..12], ["id", "type", "guid", "name", "description", "object_type", "tag", "storey", "container", "type_name", "material", "classification"]);
    assert_eq!(&h[12..], ["Pset_WallCommon.FireRating", "Pset_WallCommon.IsExternal", "Qto_WallBaseQuantities.Length"]);
    let wall = rows.iter().find(|r| r[0] == "100").unwrap();
    assert_eq!(wall[1], "IFCWALL");
    assert_eq!(wall[3], "Wall 'A'");
    assert_eq!(wall[7], "Level 1");
    assert_eq!(&wall[12..], ["REI60", "true", "4000"]);
    let slab = rows.iter().find(|r| r[0] == "300").unwrap();
    assert_eq!(slab[10], "Concrete");
    assert_eq!(&slab[11..], ["", "", "", ""]);
    assert_eq!(r.tables[0].rows as usize, rows.len() - 1);
    assert_eq!(r.tables[0].columns, h.len());
}

#[test]
fn text_is_quoted_and_escaped() {
    let big = "x".repeat(40_000);
    let m = ifc(&format!(
        "#100=IFCWALL('0000000000000000000100',$,'a,\"b\"\nc\td \\X2\\1EA0\\X0\\ _x0041_',$,$,$,$,$,$);\n#101=IFCRELCONTAINEDINSPATIALSTRUCTURE('0000000000000000000101',$,$,$,(#100),#2);\n\
#110=IFCPROPERTYSET('0000000000000000000110',$,'Big',$,(#111,#112));\n#111=IFCPROPERTYSINGLEVALUE('Text',$,IFCTEXT('{big}'),$);\n#112=IFCPROPERTYSINGLEVALUE('Empty',$,$,$);\n\
#113=IFCRELDEFINESBYPROPERTIES('0000000000000000000113',$,$,$,(#100),#110);\n"
    ));
    let name = "a,\"b\"\nc\td \u{1EA0} _x0041_";
    let csv = String::from_utf8(convert_bytes(&m, &Options { format: Some(Format::Csv), ..opts() }).unwrap().0).unwrap();
    let rows = csv_rows(&csv);
    let r = rows.iter().find(|r| r[0] == "100").unwrap();
    assert_eq!(r[3], name);
    assert_eq!(r[rows[0].iter().position(|h| h == "Big.Text").unwrap()].len(), 40_000);
    let tsv = String::from_utf8(convert_bytes(&m, &Options { format: Some(Format::Tsv), ..opts() }).unwrap().0).unwrap();
    assert!(tsv.contains("a,\"b\"\\nc\\td \u{1EA0} _x0041_\t"), "{}", &tsv[..300.min(tsv.len())]);
    assert_eq!(tsv.lines().count(), 4); // header, project, storey, wall: line breaks are escaped
    let json: Json = serde_json::from_slice(&convert_bytes(&m, &Options { format: Some(Format::Json), ..opts() }).unwrap().0).unwrap();
    let w = json.as_array().unwrap().iter().find(|r| r["id"] == 100).unwrap();
    assert_eq!(w["name"], name);
    assert_eq!(w["props"]["Big"]["Text"].as_str().unwrap().len(), 40_000);
    // Excel cuts the cell to 32767 characters and says so
    let (_, r) = convert_bytes(&m, &Options { format: Some(Format::Xlsx), ..opts() }).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains("32767")), "{:?}", r.warnings);
}

#[test]
fn for_excel_marks_the_encoding_and_keeps_formulas_as_text() {
    let names = ["=1+2", "+cmd", "-5 mm", "@SUM(A1)", "=a,\"b\"", "-5", "+1.5", "-", "a=b", "T\\X2\\01B0\\X0\\"];
    let walls: String = names.iter().enumerate().map(|(i, n)| format!("#{}=IFCWALL('00000000000000000001{i:02}',$,'{n}',$,$,$,$,$,$);\n", 100 + i)).collect();
    let m = ifc(&walls);
    let write = |format, for_excel| String::from_utf8(convert_bytes(&m, &Options { format: Some(format), for_excel, ..opts() }).unwrap().0).unwrap();
    let names_in = |csv: &str| csv_rows(csv).iter().filter(|r| r[0].len() == 3).map(|r| r[3].clone()).collect::<Vec<_>>();

    let plain = write(Format::Csv, false);
    assert!(plain.starts_with("id,"));
    assert_eq!(names_in(&plain)[..9], names[..9]);

    let csv = write(Format::Csv, true);
    assert!(csv.starts_with("\u{feff}id,"));
    assert_eq!(csv.matches('\u{feff}').count(), 1);
    assert_eq!(names_in(&csv), ["'=1+2", "'+cmd", "'-5 mm", "'@SUM(A1)", "'=a,\"b\"", "-5", "+1.5", "-", "a=b", "T\u{1b0}"]);

    let tsv = write(Format::Tsv, true);
    assert!(tsv.starts_with("\u{feff}id\t") && tsv.contains("\t'=1+2\t") && tsv.contains("\t-5\t"), "{tsv}");
}

#[test]
fn tsv_line_count() {
    let tsv = String::from_utf8(convert_bytes(&wall(), &Options { format: Some(Format::Tsv), ..opts() }).unwrap().0).unwrap();
    assert_eq!(tsv.lines().count(), 8); // header + 7 objects
    assert!(tsv.lines().all(|l| l.split('\t').count() == 15));
}

#[test]
fn tables_layouts_and_selection() {
    let m = wall();
    // relational formats: narrow elements, all four tables
    let (_, r) = convert_bytes(&m, &Options { format: Some(Format::Sqlite), ..opts() }).unwrap();
    let names: Vec<_> = r.tables.iter().map(|t| (t.name.as_str(), t.rows, t.columns)).collect();
    assert_eq!(names, [("elements", 7, 12), ("properties", 3, 6), ("tree", 6, 6), ("model", 14, 2)]);
    // one table of a multi-table format
    let (_, r) = convert_bytes(&m, &Options { format: Some(Format::Xlsx), tables: Some(vec![Table::Tree]), ..opts() }).unwrap();
    assert_eq!(r.tables.len(), 1);
    assert_eq!(r.tables[0].name, "tree");
    // a single-table format takes one table
    let e = convert_bytes(&m, &Options { format: Some(Format::Csv), tables: Some(vec![Table::Elements, Table::Tree]), ..opts() }).unwrap_err();
    assert_eq!(e.kind, ErrorKind::Option);
    for t in Table::ALL {
        let (b, r) = convert_bytes(&m, &Options { format: Some(Format::Csv), tables: Some(vec![t]), ..opts() }).unwrap();
        assert_eq!(r.tables[0].name, t.name());
        assert_eq!(csv_rows(&String::from_utf8(b).unwrap()).len() as u64, r.tables[0].rows + 1);
    }
    // the properties table
    let (b, _) = convert_bytes(&m, &Options { format: Some(Format::Csv), tables: Some(vec![Table::Properties]), ..opts() }).unwrap();
    let rows = csv_rows(&String::from_utf8(b).unwrap());
    assert_eq!(rows[0], ["element_id", "pset", "name", "value", "number", "unit"]);
    assert!(rows.contains(&vec!["100".into(), "Qto_WallBaseQuantities".into(), "Length".into(), "4000".into(), "4000".into(), "mm".into()]), "{rows:?}");
    assert!(rows.contains(&vec!["100".into(), "Pset_WallCommon".into(), "IsExternal".into(), "true".into(), "".into(), "".into()]));
    // the tree table: depth-first, parents first
    let (b, _) = convert_bytes(&m, &Options { format: Some(Format::Csv), tables: Some(vec![Table::Tree]), ..opts() }).unwrap();
    let rows = csv_rows(&String::from_utf8(b).unwrap());
    assert_eq!(rows[1][..4], ["1".to_string(), "".into(), "0".into(), "IFCPROJECT".into()]);
    assert!(rows.iter().any(|r| r[0] == "100" && r[1] == "50" && r[2] == "4"));
    // the model table
    let (b, _) = convert_bytes(&m, &Options { format: Some(Format::Csv), tables: Some(vec![Table::Model]), source: Some("wall_opening.ifc".into()), ..opts() }).unwrap();
    let rows = csv_rows(&String::from_utf8(b).unwrap());
    let get = |k: &str| rows.iter().find(|r| r[0] == k).map(|r| r[1].clone());
    assert_eq!(get("schema").as_deref(), Some("IFC4"));
    assert_eq!(get("source").as_deref(), Some("wall_opening.ifc"));
    assert_eq!(get("project").as_deref(), Some("Demo \u{c9}cole"));
    assert_eq!(get("unit.lengthunit").as_deref(), Some("mm"));
    assert!(get("generator").unwrap().starts_with("ifcnext-convert "));
    // select, types, filters, properties off
    let (b, _) = convert_bytes(&m, &Options { format: Some(Format::Csv), select: Some(vec!["Name".into(), "id".into(), "Pset_WallCommon.FireRating".into()]), types: vec!["IfcWall".into()], ..opts() }).unwrap();
    assert_eq!(csv_rows(&String::from_utf8(b).unwrap()), [vec!["name", "id", "Pset_WallCommon.FireRating"], vec!["Wall 'A'", "100", "REI60"]]);
    let (b, _) = convert_bytes(&m, &Options { format: Some(Format::Csv), filters: vec!["Pset_WallCommon.IsExternal=true".into()], properties: false, ..opts() }).unwrap();
    let rows = csv_rows(&String::from_utf8(b).unwrap());
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].len(), 12);
    let (b, _) = convert_bytes(&m, &Options { format: Some(Format::Csv), wide: Some(false), ..opts() }).unwrap();
    assert_eq!(csv_rows(&String::from_utf8(b).unwrap())[0].len(), 12);
    // bad options fail before anything is written
    for o in [Options { filters: vec!["name~".into(), "=x".into()], ..opts() }, Options { select: Some(vec!["props".into()]), ..opts() }, Options { select: Some(vec![]), ..opts() }] {
        assert_eq!(convert_bytes(&m, &Options { format: Some(Format::Csv), ..o }).unwrap_err().kind, ErrorKind::Option);
    }
}

/// Property columns match their set and property exactly, also when names
/// differ only in case or a set name has a dot; names stay unique for SQLite.
#[test]
fn property_columns_are_exact_and_unique() {
    let m = ifc(concat!(
        "#100=IFCWALL('0000000000000000000100',$,'W',$,$,$,$,$,$);\n",
        "#20=IFCPROPERTYSINGLEVALUE('X',$,IFCLABEL('upper'),$);\n",
        "#21=IFCPROPERTYSINGLEVALUE('x',$,IFCLABEL('lower'),$);\n",
        "#22=IFCPROPERTYSINGLEVALUE('Rating',$,IFCLABEL('dotted'),$);\n",
        "#30=IFCPROPERTYSET('0000000000000000000030',$,'Pset',$,(#20));\n",
        "#31=IFCPROPERTYSET('0000000000000000000031',$,'pset',$,(#21));\n",
        "#32=IFCPROPERTYSET('0000000000000000000032',$,'My.Set',$,(#22));\n",
        "#40=IFCRELDEFINESBYPROPERTIES('0000000000000000000040',$,$,$,(#100),#30);\n",
        "#41=IFCRELDEFINESBYPROPERTIES('0000000000000000000041',$,$,$,(#100),#31);\n",
        "#42=IFCRELDEFINESBYPROPERTIES('0000000000000000000042',$,$,$,(#100),#32);\n",
    ));
    let (b, _) = convert_bytes(&m, &Options { format: Some(Format::Csv), ..opts() }).unwrap();
    let rows = csv_rows(&String::from_utf8(b).unwrap());
    let w = rows.iter().find(|r| r[0] == "100").unwrap();
    let col = |name: &str| w[rows[0].iter().position(|h| h == name).unwrap_or_else(|| panic!("{name} in {:?}", rows[0]))].clone();
    assert_eq!(&rows[0][12..], ["My.Set.Rating", "Pset.X", "pset.x_2"]);
    assert_eq!((col("Pset.X"), col("pset.x_2"), col("My.Set.Rating")), ("upper".into(), "lower".into(), "dotted".into()));
    // a selected property with a dotted set; a field asked twice is one column
    let sel = Options { format: Some(Format::Csv), select: Some(vec!["name".into(), "Name".into(), "My.Set.Rating".into(), "pset.x".into()]), ..opts() };
    let (b, _) = convert_bytes(&m, &sel).unwrap();
    let rows = csv_rows(&String::from_utf8(b).unwrap());
    assert_eq!(rows[0], ["name", "My.Set.Rating", "pset.x"]);
    let w = rows.iter().find(|r| r[0] == "W").unwrap();
    assert_eq!(&w[1..], ["dotted", "lower"]);
    // SQLite: column names unique ignoring case, the file valid
    let (b, _) = convert_bytes(&m, &Options { format: Some(Format::Sqlite), wide: Some(true), ..opts() }).unwrap();
    if let Some(py) = readers_python() {
        let d = scratch("sqlite-case");
        std::fs::write(d.join("t.sqlite"), &b).unwrap();
        let out = std::process::Command::new(&py)
            .args(["-I", "-c", "import sqlite3,sys; c=sqlite3.connect(sys.argv[1]); print(c.execute('PRAGMA integrity_check').fetchone()[0], c.execute('select \"Pset.X\", \"pset.x_2\" from elements where id=100').fetchone())"])
            .arg(d.join("t.sqlite"))
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "ok ('upper', 'lower')", "{}", String::from_utf8_lossy(&out.stderr));
    }
}

#[test]
fn sqlite_writes_valid_pages() {
    // many rows (several B-tree levels), long rows (overflow pages), a wide table
    // whose CREATE TABLE does not fit on page 1
    let mut extra = String::new();
    let mut ids = vec![];
    for i in 0..3000u64 {
        let id = 1000 + i * 3;
        ids.push(format!("#{id}"));
        extra.push_str(&format!("#{id}=IFCWALL('{:0>22}',$,'W{i}',$,$,$,$,$,$);\n", id));
    }
    extra.push_str(&format!("#900=IFCRELCONTAINEDINSPATIALSTRUCTURE('0000000000000000000900',$,$,$,({}),#2);\n", ids.join(",")));
    let props: Vec<String> = (0..300).map(|k| format!("#{}", 20000 + k)).collect();
    for k in 0..300 {
        let v = if k == 7 { "y".repeat(20_000) } else { format!("v{k}") };
        extra.push_str(&format!("#{}=IFCPROPERTYSINGLEVALUE('P{k:03}',$,IFCLABEL('{v}'),$);\n", 20000 + k));
    }
    extra.push_str(&format!("#901=IFCPROPERTYSET('0000000000000000000901',$,'Wide',$,({}));\n", props.join(",")));
    extra.push_str(&format!("#902=IFCRELDEFINESBYPROPERTIES('0000000000000000000902',$,$,$,({}),#901);\n", ids[..50].join(",")));
    let m = ifc(&extra);
    for wide in [false, true] {
        let (b, r) = convert_bytes(&m, &Options { format: Some(Format::Sqlite), wide: Some(wide), ..opts() }).unwrap();
        assert_eq!(&b[..16], b"SQLite format 3\0");
        let pages = u32::from_be_bytes(b[28..32].try_into().unwrap()) as usize;
        assert_eq!(pages * 4096, b.len());
        assert_eq!(r.tables[0].rows, 3002); // walls, project, storey
        assert_eq!(r.tables[1].rows, 50 * 300);
        assert_eq!(r.tables[0].columns, if wide { 312 } else { 12 });
        if let Some(py) = readers_python() {
            let d = scratch(&format!("sqlite-{wide}"));
            std::fs::write(d.join("t.sqlite"), &b).unwrap();
            let out = std::process::Command::new(&py)
                .args(["-I", "-c", "import sqlite3,sys; c=sqlite3.connect(sys.argv[1]); print(c.execute('PRAGMA integrity_check').fetchone()[0], c.execute('select count(*) from elements').fetchone()[0], c.execute('select length(value) from properties where name=\"P007\" limit 1').fetchone()[0], c.execute('select name from elements where id=1003').fetchone()[0])"])
                .arg(d.join("t.sqlite"))
                .output()
                .unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "ok 3002 20000 W1", "{}", String::from_utf8_lossy(&out.stderr));
        }
    }
    // more columns than SQLite allows
    let props: Vec<String> = (0..2100).map(|k| format!("#{}", 40000 + k)).collect();
    let mut extra = String::from("#100=IFCWALL('0000000000000000000100',$,'W',$,$,$,$,$,$);\n");
    for k in 0..2100 {
        extra.push_str(&format!("#{}=IFCPROPERTYSINGLEVALUE('P{k}',$,IFCREAL(1.),$);\n", 40000 + k));
    }
    extra.push_str(&format!("#101=IFCPROPERTYSET('0000000000000000000101',$,'S',$,({}));\n#102=IFCRELDEFINESBYPROPERTIES('0000000000000000000102',$,$,$,(#100),#101);\n", props.join(",")));
    let m = ifc(&extra);
    let e = convert_bytes(&m, &Options { format: Some(Format::Sqlite), wide: Some(true), ..opts() }).unwrap_err();
    assert_eq!(e.kind, ErrorKind::Limit);
    assert!(e.message.contains("2000"));
    convert_bytes(&m, &Options { format: Some(Format::Sqlite), ..opts() }).unwrap();
    let (_, r) = convert_bytes(&m, &Options { format: Some(Format::Xlsx), ..opts() }).unwrap();
    assert_eq!(r.tables[0].columns, 2112);
}

#[test]
fn parquet_footer_and_row_groups() {
    // 70 000 property rows: two row groups
    let mut extra = String::from("#100=IFCWALL('0000000000000000000100',$,'W',$,$,$,$,$,$);\n");
    let mut sets = vec![];
    for s in 0..700 {
        let props: Vec<String> = (0..100).map(|k| format!("#{}", 100_000 + s * 100 + k)).collect();
        for k in 0..100 {
            let v = if k % 3 == 0 { "IFCBOOLEAN(.T.)".to_string() } else { format!("IFCREAL({k}.5)") };
            extra.push_str(&format!("#{}=IFCPROPERTYSINGLEVALUE('P{k}',$,{v},$);\n", 100_000 + s * 100 + k));
        }
        extra.push_str(&format!("#{}=IFCPROPERTYSET('{:0>22}',$,'S{s}',$,({}));\n", 50_000 + s, 50_000 + s, props.join(",")));
        sets.push(format!("#{}", 50_000 + s));
    }
    for (i, s) in sets.iter().enumerate() {
        extra.push_str(&format!("#{}=IFCRELDEFINESBYPROPERTIES('{:0>22}',$,$,$,(#100),{s});\n", 60_000 + i, 60_000 + i));
    }
    let m = ifc(&extra);
    let (b, r) = convert_bytes(&m, &Options { format: Some(Format::Parquet), tables: Some(vec![Table::Properties]), ..opts() }).unwrap();
    assert_eq!(r.tables[0].rows, 70_000);
    assert_eq!(&b[..4], b"PAR1");
    assert_eq!(&b[b.len() - 4..], b"PAR1");
    let footer = u32::from_le_bytes(b[b.len() - 8..b.len() - 4].try_into().unwrap()) as usize;
    assert!(footer < b.len());
    if let Some(py) = readers_python() {
        let d = scratch("parquet");
        std::fs::write(d.join("p.parquet"), &b).unwrap();
        let out = std::process::Command::new(&py)
            .args(["-I", "-c", "import pyarrow.parquet as pq,sys; f=pq.ParquetFile(sys.argv[1]); t=f.read(); print(f.metadata.num_row_groups, t.num_rows, t.column('number').null_count, sum(1 for v in t.column('value').to_pylist() if v=='true'))"])
            .arg(d.join("p.parquet"))
            .output()
            .unwrap();
        // booleans have no number: 34 of every 100
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "2 70000 23800 23800", "{}", String::from_utf8_lossy(&out.stderr));
    }
    // the wide elements table: one column of 70 000 properties would be too many for nothing; use a few
    let (b, r) = convert_bytes(&wall(), &Options { format: Some(Format::Parquet), ..opts() }).unwrap();
    assert_eq!(r.tables[0].columns, 15);
    let s = String::from_utf8_lossy(&b);
    assert!(s.contains("ifcnext.units") && s.contains("Qto_WallBaseQuantities.Length"));
}

const SCHEDULE: &str = "\
#20=IFCWORKSCHEDULE('0000000000000000000020',$,'Construction',$,$,'WS1',$,$,$,$,$,'2024-01-15T08:00:00',$,.PLANNED.);\n\
#30=IFCTASK('0000000000000000000030',$,'Structure',$,$,'S',$,$,$,.F.,$,$,.CONSTRUCTION.);\n\
#31=IFCTASK('0000000000000000000031',$,'Foundations',$,$,'S.1',$,$,$,.F.,$,#41,.CONSTRUCTION.);\n\
#32=IFCTASK('0000000000000000000032',$,'Columns',$,$,'S.2',$,$,$,.F.,$,#42,.CONSTRUCTION.);\n\
#33=IFCTASK('0000000000000000000033',$,'Topping out',$,$,'M1',$,$,$,.T.,$,#43,.CONSTRUCTION.);\n\
#34=IFCTASK('0000000000000000000034',$,'Loose\tend',$,$,$,$,$,$,.F.,$,$,.CONSTRUCTION.);\n\
#41=IFCTASKTIME($,$,$,.WORKTIME.,'P5D','2024-01-15T08:00:00',$,$,$,$,$,$,$,$,$,$,'2024-01-15T08:00:00',$,$,0.5);\n\
#42=IFCTASKTIME($,$,$,.WORKTIME.,'P2W','2024-01-22T08:00:00','2024-02-02T17:00:00',$,$,$,$,$,$,$,$,$,$,$,$,$);\n\
#43=IFCTASKTIME($,$,$,.WORKTIME.,'P0D','2024-02-02T17:00:00',$,$,$,$,$,$,$,$,$,$,$,$,$,$);\n\
#50=IFCRELNESTS('0000000000000000000050',$,$,$,#30,(#31,#32));\n\
#51=IFCRELASSIGNSTOCONTROL('0000000000000000000051',$,$,$,(#30,#33),$,#20);\n\
#60=IFCRELSEQUENCE('0000000000000000000060',$,$,$,#31,#32,#61,.FINISH_START.,$);\n\
#61=IFCLAGTIME($,$,$,IFCDURATION('P1D'),.WORKTIME.);\n\
#62=IFCRELSEQUENCE('0000000000000000000062',$,$,$,#32,#33,$,.FINISH_FINISH.,$);\n\
#63=IFCRELSEQUENCE('0000000000000000000063',$,$,$,#30,#33,$,.FINISH_START.,$);\n";

/// The tables of an XER file: name → records as field → value.
fn xer(s: &str) -> std::collections::BTreeMap<String, Vec<std::collections::BTreeMap<String, String>>> {
    let mut t = std::collections::BTreeMap::new();
    let (mut cur, mut fields) = (String::new(), vec![]);
    let lines: Vec<&str> = s.lines().collect();
    assert!(lines[0].starts_with("ERMHDR\t"));
    assert_eq!(*lines.last().unwrap(), "%E");
    for l in &lines[1..lines.len() - 1] {
        let mut it = l.split('\t');
        match it.next().unwrap() {
            "%T" => {
                cur = it.next().unwrap().to_string();
                t.insert(cur.clone(), vec![]);
            }
            "%F" => fields = it.map(str::to_string).collect(),
            "%R" => {
                let v: Vec<&str> = it.collect();
                assert_eq!(v.len(), fields.len(), "{cur}");
                t.get_mut(&cur).unwrap().push(fields.iter().cloned().zip(v.iter().map(|s| s.to_string())).collect());
            }
            x => panic!("unexpected line {x}"),
        }
    }
    t
}

#[test]
fn xer_from_an_ifc4_schedule() {
    let (b, r) = convert_bytes(&ifc(SCHEDULE), &Options { format: Some(Format::Xer), ..opts() }).unwrap();
    let t = xer(&String::from_utf8(b).unwrap());
    let counts: Vec<_> = r.tables.iter().map(|t| (t.name.as_str(), t.rows)).collect();
    assert_eq!(counts, [("CALENDAR", 1), ("PROJECT", 1), ("PROJWBS", 3), ("TASK", 4), ("TASKPRED", 2)]);
    assert!(r.warnings.iter().any(|w| w.contains("1 task relationships")), "{:?}", r.warnings);
    let wbs = &t["PROJWBS"];
    assert_eq!(wbs[0]["wbs_name"], "Tower");
    assert_eq!(wbs[0]["proj_node_flag"], "Y");
    assert_eq!((wbs[1]["wbs_name"].as_str(), wbs[1]["parent_wbs_id"].as_str()), ("Construction", "1"));
    assert_eq!((wbs[2]["wbs_short_name"].as_str(), wbs[2]["parent_wbs_id"].as_str()), ("S", "2"));
    let task = |code: &str| t["TASK"].iter().find(|x| x["task_code"] == code).unwrap_or_else(|| panic!("{code}")).clone();
    let f = task("S.1");
    assert_eq!((f["wbs_id"].as_str(), f["target_drtn_hr_cnt"].as_str(), f["remain_drtn_hr_cnt"].as_str()), ("3", "40", "20"));
    assert_eq!((f["early_start_date"].as_str(), f["early_end_date"].as_str()), ("2024-01-15 08:00", "2024-01-19 17:00"));
    assert_eq!((f["status_code"].as_str(), f["phys_complete_pct"].as_str(), f["act_start_date"].as_str()), ("TK_Active", "50", "2024-01-15 08:00"));
    let c = task("S.2");
    assert_eq!((c["target_drtn_hr_cnt"].as_str(), c["early_end_date"].as_str(), c["status_code"].as_str()), ("80", "2024-02-02 17:00", "TK_NotStart"));
    let ms = task("M1");
    assert_eq!((ms["task_type"].as_str(), ms["target_drtn_hr_cnt"].as_str(), ms["wbs_id"].as_str()), ("TT_Mile", "0", "2"));
    let loose = t["TASK"].iter().find(|x| x["task_name"] == "Loose end").unwrap();
    assert_eq!((loose["wbs_id"].as_str(), loose["early_start_date"].as_str(), loose["target_drtn_hr_cnt"].as_str()), ("1", "2024-01-15 08:00", "8"));
    assert!(loose["task_code"].starts_with('A'));
    let preds = &t["TASKPRED"];
    assert_eq!((preds[0]["pred_task_id"].as_str(), preds[0]["task_id"].as_str(), preds[0]["pred_type"].as_str(), preds[0]["lag_hr_cnt"].as_str()), (f["task_id"].as_str(), c["task_id"].as_str(), "PR_FS", "8"));
    assert_eq!((preds[1]["pred_type"].as_str(), preds[1]["lag_hr_cnt"].as_str()), ("PR_FF", "0"));
    let p = &t["PROJECT"][0];
    assert_eq!((p["proj_short_name"].as_str(), p["plan_start_date"].as_str(), p["plan_end_date"].as_str()), ("Tower", "2024-01-15 08:00", "2024-02-02 17:00"));
    assert_eq!(t["CALENDAR"][0]["day_hr_cnt"], "8");
}

#[test]
fn xer_from_an_ifc2x3_schedule() {
    let src = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','2024-01-01T00:00:00',(''),(''),'','','');\nFILE_SCHEMA(('IFC2X3'));\nENDSEC;\nDATA;\n\
#1=IFCPROJECT('0000000000000000000001',$,'Old',$,$,$,$,$,$);\n\
#10=IFCTASK('0000000000000000000010',$,'Dig',$,$,'T1',$,$,.F.,$);\n\
#11=IFCTASK('0000000000000000000011',$,'Pour',$,$,'T2',$,$,.F.,$);\n\
#20=IFCSCHEDULETIMECONTROL('0000000000000000000020',$,$,$,$,$,$,$,#30,$,$,$,$,86400.,$,$,$,$,$,$,$,$,$);\n\
#30=IFCDATEANDTIME(#31,#32);\n#31=IFCCALENDARDATE(5,3,2024);\n#32=IFCLOCALTIME(8,0,$,$,$);\n\
#21=IFCRELASSIGNSTASKS('0000000000000000000021',$,$,$,(#10),$,$,#20);\n\
#40=IFCRELSEQUENCE('0000000000000000000040',$,$,$,#10,#11,7200.,.START_START.);\n\
ENDSEC;\nEND-ISO-10303-21;\n";
    let m = Model::from_bytes(src.as_bytes().to_vec()).unwrap();
    let (b, _) = convert_bytes(&m, &Options { format: Some(Format::Xer), ..opts() }).unwrap();
    let t = xer(&String::from_utf8(b).unwrap());
    let dig = &t["TASK"][0];
    assert_eq!((dig["task_code"].as_str(), dig["early_start_date"].as_str(), dig["target_drtn_hr_cnt"].as_str(), dig["early_end_date"].as_str()), ("T1", "2024-03-05 08:00", "24", "2024-03-07 17:00"));
    assert_eq!((t["TASKPRED"][0]["pred_type"].as_str(), t["TASKPRED"][0]["lag_hr_cnt"].as_str()), ("PR_SS", "2"));
}

/// Links and codes P6 would refuse are cleaned; time of day and elapsed time are kept.
#[test]
fn xer_cleans_links_and_codes() {
    let src = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','2024-01-01T00:00:00',(''),(''),'','','');\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
#1=IFCPROJECT('0000000000000000000001',$,'Tower',$,$,$,$,$,$);\n\
#31=IFCTASK('0000000000000000000031',$,'Afternoon',$,$,'A',$,$,$,.F.,$,#41,.CONSTRUCTION.);\n\
#41=IFCTASKTIME($,$,$,.WORKTIME.,'PT8H','2024-01-15T13:00:00',$,$,$,$,$,$,$,$,$,$,$,$,$,$);\n\
#32=IFCTASK('0000000000000000000032',$,'Elapsed',$,$,'B',$,$,$,.F.,$,#42,.CONSTRUCTION.);\n\
#42=IFCTASKTIME($,$,$,.ELAPSEDTIME.,'P2D','2024-01-15T08:00:00',$,$,$,$,$,$,$,$,$,$,$,$,$,$);\n\
#33=IFCTASK('0000000000000000000033',$,'Dup',$,$,'A',$,$,$,.F.,$,#43,.CONSTRUCTION.);\n\
#43=IFCTASKTIME($,$,$,.WORKTIME.,'P99999999999D','2024-02-31T08:00:00',$,$,$,$,$,$,$,$,$,$,$,$,$,$);\n\
#60=IFCRELSEQUENCE('0000000000000000000060',$,$,$,#31,#32,#70,.FINISH_START.,$);\n\
#70=IFCLAGTIME($,$,$,IFCDURATION('-P1D'),.WORKTIME.);\n\
#61=IFCRELSEQUENCE('0000000000000000000061',$,$,$,#32,#31,$,.FINISH_START.,$);\n\
#62=IFCRELSEQUENCE('0000000000000000000062',$,$,$,#33,#33,$,.FINISH_START.,$);\n\
#63=IFCRELSEQUENCE('0000000000000000000063',$,$,$,#31,#32,$,.FINISH_START.,$);\n\
ENDSEC;\nEND-ISO-10303-21;\n";
    let m = Model::from_bytes(src.as_bytes().to_vec()).unwrap();
    let (b, r) = convert_bytes(&m, &Options { format: Some(Format::Xer), ..opts() }).unwrap();
    let t = xer(&String::from_utf8(b).unwrap());
    let row = |name: &str| t["TASK"].iter().find(|x| x["task_name"] == name).unwrap().clone();
    let a = row("Afternoon");
    assert_eq!((a["early_start_date"].as_str(), a["early_end_date"].as_str()), ("2024-01-15 13:00", "2024-01-16 12:00"));
    let e = row("Elapsed");
    assert_eq!((e["early_end_date"].as_str(), e["target_drtn_hr_cnt"].as_str()), ("2024-01-17 08:00", "16"));
    // a code used twice gets a suffix; a bad date and an endless duration fall back to defaults
    let d = row("Dup");
    assert_eq!((d["task_code"].as_str(), d["early_start_date"].as_str(), d["target_drtn_hr_cnt"].as_str()), ("A-2", "2024-01-15 08:00", "8"));
    // one link left (the loop, the self link and the repeat are dropped), its lead kept
    assert_eq!(t["TASKPRED"].len(), 1);
    assert_eq!(t["TASKPRED"][0]["lag_hr_cnt"], "-8");
    assert!(r.warnings.iter().any(|w| w.starts_with("3 task relationships")), "{:?}", r.warnings);
    assert!(r.warnings.iter().any(|w| w.starts_with("1 activities had a code")), "{:?}", r.warnings);
}

/// Overlapping work has two links, SS and FF: P6 takes one of each type between
/// two activities. The second was left out; only a repeat of a type is.
#[test]
fn xer_keeps_one_link_of_each_type() {
    let m = ifc(concat!(
        "#31=IFCTASK('0000000000000000000031',$,'Trench',$,$,'A',$,$,$,.F.,$,$,.CONSTRUCTION.);\n",
        "#32=IFCTASK('0000000000000000000032',$,'Pipe',$,$,'B',$,$,$,.F.,$,$,.CONSTRUCTION.);\n",
        "#60=IFCRELSEQUENCE('0000000000000000000060',$,$,$,#31,#32,$,.START_START.,$);\n",
        "#61=IFCRELSEQUENCE('0000000000000000000061',$,$,$,#31,#32,$,.FINISH_FINISH.,$);\n",
        "#62=IFCRELSEQUENCE('0000000000000000000062',$,$,$,#31,#32,$,.START_START.,$);\n",
    ));
    let (b, r) = convert_bytes(&m, &Options { format: Some(Format::Xer), ..opts() }).unwrap();
    let t = xer(&String::from_utf8(b).unwrap());
    let links: Vec<_> = t["TASKPRED"].iter().map(|x| (x["pred_task_id"].as_str(), x["task_id"].as_str(), x["pred_type"].as_str())).collect();
    assert_eq!(links, [("1", "2", "PR_SS"), ("1", "2", "PR_FF")]);
    assert!(r.warnings.iter().any(|w| w.starts_with("1 task relationships")), "{:?}", r.warnings);
}

/// A ratio lag is a share of the predecessor's duration; WBS short names are unique.
#[test]
fn xer_ratio_lags_and_unique_wbs() {
    let m = ifc(concat!(
        "#31=IFCTASK('0000000000000000000031',$,'Phase one',$,$,'SUMMARY',$,$,$,.F.,$,$,.CONSTRUCTION.);\n",
        "#32=IFCTASK('0000000000000000000032',$,'Phase two',$,$,'SUMMARY',$,$,$,.F.,$,$,.CONSTRUCTION.);\n",
        "#33=IFCTASK('0000000000000000000033',$,'Dig',$,$,'D',$,$,$,.F.,$,#43,.CONSTRUCTION.);\n",
        "#43=IFCTASKTIME($,$,$,.WORKTIME.,'P2D','2024-01-15T08:00:00',$,$,$,$,$,$,$,$,$,$,$,$,$,$);\n",
        "#34=IFCTASK('0000000000000000000034',$,'Pour',$,$,'P',$,$,$,.F.,$,$,.CONSTRUCTION.);\n",
        "#50=IFCRELNESTS('0000000000000000000050',$,$,$,#31,(#33));\n",
        "#51=IFCRELNESTS('0000000000000000000051',$,$,$,#32,(#34));\n",
        "#60=IFCRELSEQUENCE('0000000000000000000060',$,$,$,#33,#34,#61,.FINISH_START.,$);\n",
        "#61=IFCLAGTIME($,$,$,IFCRATIOMEASURE(0.25),.WORKTIME.);\n",
    ));
    let (b, _) = convert_bytes(&m, &Options { format: Some(Format::Xer), ..opts() }).unwrap();
    let t = xer(&String::from_utf8(b).unwrap());
    // a quarter of 16 hours
    assert_eq!(t["TASKPRED"][0]["lag_hr_cnt"], "4");
    let mut names: Vec<&str> = t["PROJWBS"].iter().map(|w| w["wbs_short_name"].as_str()).collect();
    names.sort();
    assert!(names.contains(&"SUMMARY") && names.contains(&"SUMMARY-2"), "{names:?}");
    assert!(names.iter().all(|n| n.chars().count() <= 20));
}

#[test]
fn xer_from_elements() {
    let m = wall();
    let e = convert_bytes(&m, &Options { format: Some(Format::Xer), ..opts() }).unwrap_err();
    assert_eq!(e.kind, ErrorKind::Model);
    assert!(e.message.contains("elements"));
    let (b, r) = convert_bytes(&m, &Options { format: Some(Format::Xer), activities: Activities::Elements, ..opts() }).unwrap();
    let t = xer(&String::from_utf8(b).unwrap());
    assert_eq!(r.tables.iter().find(|t| t.name == "TASK").unwrap().rows, 2);
    let names: Vec<_> = t["PROJWBS"].iter().map(|w| w["wbs_name"].clone()).collect();
    assert_eq!(names, ["Demo \u{c9}cole", "Level 1"]);
    let codes: Vec<_> = t["TASK"].iter().map(|x| (x["task_code"].clone(), x["task_name"].clone())).collect();
    assert_eq!(codes, [("0aS3BCk291UvhgP2a6eflL".to_string(), "Wall Wall 'A'".to_string()), ("0dS3BCk291UvhgP2a6eflL".to_string(), "Slab Slab".to_string())]);
}

#[test]
fn options_without_effect_are_named() {
    let keys = |o: &Options, f: Format| o.without_effect(f).into_iter().map(|x| x.0).collect::<Vec<_>>();
    let o = Options { center: true, for_excel: true, ..opts() };
    assert_eq!(keys(&o, Format::Csv), ["center"]);
    assert_eq!(keys(&o, Format::Xlsx), ["center", "for_excel"]);
    assert_eq!(keys(&o, Format::Glb), ["for_excel"]);
    let all = serde_json::json!({"tables": "elements", "wide": true, "select": "name", "properties": false, "exclude": "", "openings": false, "segments": 12, "y_up": true,
        "center": true, "split_mb": 10, "embed": true, "instances": 2, "for_excel": true, "activities": "elements", "duckdb": "x"});
    let o = Options::from_json(&all).unwrap();
    assert_eq!(keys(&o, Format::Stl).len(), 10);
    for f in ["csv", "xlsx", "xer", "glb", "gltf", "obj", "duckdb"] {
        assert_eq!(keys(&Options::default(), Format::parse(f).unwrap()), [""; 0]);
    }
    assert_eq!(keys(&Options { types: vec!["IfcWall".into()], ..opts() }, Format::Xer), ["types"]);
}

#[test]
fn geometry_options() {
    let d = scratch("geom");
    let m = wall();
    let tri = |r: &Report| r.geometry.as_ref().unwrap().triangles;
    let only_wall = convert_file(&m, &d.join("w.stl"), &Options { types: vec!["IfcWall".into()], ..opts() }).unwrap();
    assert_eq!(only_wall.geometry.as_ref().unwrap().products, 1);
    let by_filter = convert_file(&m, &d.join("f.stl"), &Options { filters: vec!["name=Slab".into()], ..opts() }).unwrap();
    assert_eq!(by_filter.geometry.as_ref().unwrap().products, 1);
    assert_eq!(tri(&only_wall) + tri(&by_filter), 44);
    let none = convert_file(&m, &d.join("n.glb"), &Options { types: vec!["IfcDoor".into()], ..opts() }).unwrap();
    assert_eq!(none.geometry.as_ref().unwrap().products, 0);
    let b = std::fs::read(d.join("n.glb")).unwrap();
    assert_eq!(&b[..4], b"glTF");
    // openings off: a plain box wall
    let solid = convert_file(&m, &d.join("s.stl"), &Options { openings: false, types: vec!["IfcWall".into()], ..opts() }).unwrap();
    assert_eq!(tri(&solid), 12);
    // centred: the box is around the origin
    let (b, _) = convert_bytes(&m, &Options { format: Some(Format::Gltf), center: true, ..opts() }).unwrap();
    let g: Json = serde_json::from_slice(&b).unwrap();
    let (lo, hi) = bounds(&g);
    for k in 0..3 {
        assert!((lo[k] + hi[k]).abs() < 1e-3, "{lo:?} {hi:?}");
    }
    assert!(g["buffers"][0]["uri"].as_str().unwrap().starts_with("data:application/octet-stream;base64,"));
    // Z-up glTF when asked: the wall's height (3 m) is on Z
    let (b, _) = convert_bytes(&m, &Options { format: Some(Format::Gltf), y_up: Some(false), types: vec!["IfcWall".into()], ..opts() }).unwrap();
    let (lo, hi) = bounds(&serde_json::from_slice(&b).unwrap());
    assert!((hi[2] - lo[2] - 3.0).abs() < 1e-4, "{lo:?} {hi:?}");
    let (b, _) = convert_bytes(&m, &Options { format: Some(Format::Gltf), types: vec!["IfcWall".into()], ..opts() }).unwrap();
    let (lo, hi) = bounds(&serde_json::from_slice(&b).unwrap());
    assert!((hi[1] - lo[1] - 3.0).abs() < 1e-4, "{lo:?} {hi:?}");
    // far from the origin: the numbers of a GLB are too coarse there, unless it is centred
    let far = String::from_utf8(m.bytes().to_vec()).unwrap().replace("IFCCARTESIANPOINT((0.,0.,0.))", "IFCCARTESIANPOINT((500000.,5800000.,0.))");
    let far = Model::from_bytes(far.into_bytes()).unwrap();
    for (center, told) in [(false, 1), (true, 0)] {
        let (_, r) = convert_bytes(&far, &Options { format: Some(Format::Glb), center, ..opts() }).unwrap();
        assert_eq!(r.warnings.iter().filter(|w| w.contains("from the origin")).count(), told, "{:?}", r.warnings);
    }
    // OBJ is text and keeps the shape there
    let r = convert_file(&far, &d.join("far.obj"), &opts()).unwrap();
    assert!(r.warnings.iter().all(|w| !w.contains("from the origin")), "{:?}", r.warnings);
    assert!(convert_bytes(&m, &Options { format: Some(Format::Glb), ..opts() }).unwrap().1.warnings.is_empty());
    // a .gltf on disk has its buffer next to it
    let r = convert_file(&m, &d.join("m.gltf"), &opts()).unwrap();
    assert_eq!(r.files, [d.join("m.gltf"), d.join("m.bin")]);
    let g: Json = serde_json::from_slice(&std::fs::read(d.join("m.gltf")).unwrap()).unwrap();
    assert_eq!(g["buffers"][0]["uri"], "m.bin");
    assert_eq!(g["buffers"][0]["byteLength"].as_u64().unwrap(), std::fs::metadata(d.join("m.bin")).unwrap().len());
    // USD: the classes and ids
    let usd = String::from_utf8(convert_bytes(&m, &Options { format: Some(Format::Usda), ..opts() }).unwrap().0).unwrap();
    assert!(usd.starts_with("#usda 1.0\n"));
    assert!(usd.contains("def Xform \"IFCWALL_100\"") && usd.contains("custom string ifc:globalId = \"0aS3BCk291UvhgP2a6eflL\"") && usd.contains("upAxis = \"Z\""));
    // OBJ: groups by GlobalId, the MTL next to it
    let r = convert_file(&m, &d.join("o.obj"), &opts()).unwrap();
    assert_eq!(r.files, [d.join("o.obj"), d.join("o.mtl")]);
    let obj = std::fs::read_to_string(d.join("o.obj")).unwrap();
    assert!(obj.contains("mtllib o.mtl") && obj.contains("g 0aS3BCk291UvhgP2a6eflL"));
}

/// Bounds of every POSITION accessor of a glTF.
fn bounds(g: &Json) -> ([f64; 3], [f64; 3]) {
    let mut lo = [f64::MAX; 3];
    let mut hi = [f64::MIN; 3];
    for a in g["accessors"].as_array().unwrap() {
        if a["type"] == "VEC3" {
            for k in 0..3 {
                lo[k] = lo[k].min(a["min"][k].as_f64().unwrap());
                hi[k] = hi[k].max(a["max"][k].as_f64().unwrap());
            }
        }
    }
    (lo, hi)
}

#[test]
fn glb_splits_into_parts() {
    let d = scratch("split");
    let m = Model::open(data("geometry.ifc")).unwrap();
    let whole = convert_file(&m, &d.join("whole.glb"), &opts()).unwrap();
    let r = convert_file(&m, &d.join("m.glb"), &Options { split_bytes: Some(1), ..opts() }).unwrap();
    let g = r.geometry.as_ref().unwrap();
    assert_eq!(r.files.len(), g.products, "one part per product with a 1-byte limit");
    assert!(r.files.iter().enumerate().all(|(i, f)| f.file_name().unwrap().to_string_lossy() == format!("m.part{}.glb", i + 1)));
    assert!(!d.join("m.glb").exists());
    assert_eq!(g.triangles, whole.geometry.as_ref().unwrap().triangles);
    // converting again in one file removes the parts of before; splitting again removes it
    let parts = r.files.len();
    let one = convert_file(&m, &d.join("m.glb"), &opts()).unwrap();
    assert_eq!(one.files, [d.join("m.glb")]);
    assert!((1..=parts).all(|n| !d.join(format!("m.part{n}.glb")).exists()));
    convert_file(&m, &d.join("m.glb"), &Options { split_bytes: Some(1), ..opts() }).unwrap();
    assert!(!d.join("m.glb").exists() && d.join("m.part1.glb").exists());
    // without overwrite nothing else is touched
    std::fs::write(d.join("k.part9.glb"), "keep").unwrap();
    convert_file(&m, &d.join("k.glb"), &Options { overwrite: false, ..opts() }).unwrap();
    assert!(d.join("k.part9.glb").exists());
}

/// Replacing the output keeps what the file is: a link leads to the new file,
/// permissions stay, and a read-only file is refused and kept.
#[cfg(unix)]
#[test]
fn replacing_an_output_keeps_links_and_permissions() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let m = wall();
    let d = scratch("links");
    std::fs::create_dir_all(d.join("real")).unwrap();
    let (real, link) = (d.join("real/w.csv"), d.join("w.csv"));
    std::fs::write(&real, "old").unwrap();
    symlink("real/w.csv", &link).unwrap();
    let mode = |mode| std::fs::set_permissions(&real, PermissionsExt::from_mode(mode)).unwrap();
    mode(0o600);
    convert_file(&m, &link, &opts()).unwrap();
    assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
    let text = std::fs::read_to_string(&real).unwrap();
    assert!(text.starts_with("id,"), "{text}");
    assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o600);
    mode(0o444);
    let e = convert_file(&m, &link, &Options { types: vec!["IfcSlab".into()], ..opts() }).unwrap_err();
    assert!(e.to_string().contains("read-only"), "{e}");
    assert_eq!(std::fs::read_to_string(&real).unwrap(), text);
    assert_eq!(std::fs::read_dir(d.join("real")).unwrap().count(), 1, "no temporary file is left");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn existing_files_are_kept_unless_overwrite() {
    let d = scratch("exists");
    let m = wall();
    let p = d.join("w.csv");
    std::fs::write(&p, "keep").unwrap();
    let e = convert_file(&m, &p, &Options::default()).unwrap_err();
    assert_eq!(e.kind, ErrorKind::Exists);
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "keep");
    convert_file(&m, &p, &Options { overwrite: true, ..Options::default() }).unwrap();
    assert!(std::fs::read_to_string(&p).unwrap().starts_with("id,type"));
    // a second file (the .mtl of an .obj) that exists stops the whole conversion
    std::fs::write(d.join("o.mtl"), "keep").unwrap();
    assert_eq!(convert_file(&m, &d.join("o.obj"), &Options::default()).unwrap_err().kind, ErrorKind::Exists);
    assert!(!d.join("o.obj").exists());
    assert_eq!(std::fs::read_to_string(d.join("o.mtl")).unwrap(), "keep");
    let left: Vec<_> = std::fs::read_dir(&d).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name()).collect();
    assert_eq!(left.len(), 2, "{left:?}");
    // the format comes from the extension, or is named
    assert_eq!(convert_file(&m, &d.join("x.dwg"), &opts()).unwrap_err().kind, ErrorKind::Option);
    assert_eq!(convert_file(&m, &d.join("noext"), &opts()).unwrap_err().kind, ErrorKind::Option);
    let r = convert_file(&m, &d.join("data.out"), &Options { format: Some(Format::Json), ..opts() }).unwrap();
    assert_eq!(r.format, Format::Json);
}

#[test]
fn duckdb_without_the_program_fails_cleanly() {
    let d = scratch("duck-missing");
    let o = Options { duckdb: Some(d.join("no-such-duckdb")), ..opts() };
    let e = convert_file(&wall(), &d.join("w.duckdb"), &o).unwrap_err();
    assert_eq!(e.kind, ErrorKind::Tool);
    assert!(e.message.contains("install DuckDB"), "{}", e.message);
    assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0, "nothing is left behind");
}

#[test]
fn duckdb_with_the_program() {
    // IFCNEXT_DUCKDB (or duckdb on the PATH) must be a working duckdb program
    let Some(prog) = std::env::var_os("IFCNEXT_DUCKDB") else { return skipped("duckdb", "IFCNEXT_DUCKDB") };
    let d = scratch("duck");
    let r = convert_file(&wall(), &d.join("w.duckdb"), &Options { duckdb: Some(prog.into()), ..opts() }).unwrap();
    assert_eq!(r.tables.len(), 4);
    assert!(std::fs::metadata(d.join("w.duckdb")).unwrap().len() > 0);
    let left: Vec<_> = std::fs::read_dir(&d).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name()).collect();
    assert_eq!(left.len(), 1, "only the database is left: {left:?}");
}

#[cfg(feature = "json")]
#[test]
fn reports_as_json() {
    let (_, r) = convert_bytes(&wall(), &Options { format: Some(Format::Glb), ..opts() }).unwrap();
    let j = r.to_json();
    assert_eq!(j["format"], "glb");
    assert_eq!(j["geometry"]["triangles"], 44);
    assert_eq!(j["geometry"]["failed"], 0);
    let o = Options::from_json(&serde_json::json!({"format": "xlsx", "tables": "elements,tree", "properties": false})).unwrap();
    let (_, r) = convert_bytes(&wall(), &o).unwrap();
    assert_eq!(r.to_json()["tables"].as_array().unwrap().len(), 2);
}

/// A Python with the readers of tests/readers.py, when one is configured.
fn readers_python() -> Option<PathBuf> {
    std::env::var_os("IFCNEXT_CONVERT_READERS").map(PathBuf::from)
}

/// A check that needs an outside program is skipped, unless IFCNEXT_CONVERT_REQUIRE
/// (comma separated) names it: then the missing variable is a failure.
fn skipped(check: &str, var: &str) {
    let required = std::env::var("IFCNEXT_CONVERT_REQUIRE").unwrap_or_default();
    assert!(!required.split(',').any(|c| c.trim() == check), "IFCNEXT_CONVERT_REQUIRE has {check}, but {var} is not set");
}

#[test]
fn readers_agree() {
    let Some(py) = readers_python() else { return skipped("readers", "IFCNEXT_CONVERT_READERS") };
    let d = scratch("readers");
    for (model, stem) in [(data("wall_opening.ifc"), "wall"), (data("geometry.ifc"), "geometry"), (data("ifc2x3_feet.ifc"), "feet")] {
        let m = Model::open(&model).unwrap();
        for i in FORMATS {
            if i.format == Format::Duckdb && std::env::var_os("IFCNEXT_DUCKDB").is_none() {
                skipped("duckdb", "IFCNEXT_DUCKDB");
                continue;
            }
            if i.format == Format::Xer {
                continue;
            }
            convert_file(&m, &d.join(format!("{stem}.{}", i.extensions[0])), &opts()).unwrap_or_else(|e| panic!("{stem} {}: {e}", i.name));
        }
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/readers.py");
        let out = std::process::Command::new(&py).args(["-I", "-X", "utf8"]).arg(&script).arg(&d).arg(stem).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{stem}:\n{text}\n{}", String::from_utf8_lossy(&out.stderr));
    }
    // the schedule, too
    convert_file(&ifc(SCHEDULE), &d.join("sched.xer"), &Options { format: Some(Format::Xer), ..opts() }).unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/readers.py");
    let out = std::process::Command::new(&py).args(["-I", "-X", "utf8"]).arg(&script).arg(&d).arg("sched").output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
}

/// An IFC2X3 model with a project and these DATA lines.
fn ifc2x3(lines: &str) -> Model {
    let head = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','2024-01-01T00:00:00',(''),(''),'','','');\nFILE_SCHEMA(('IFC2X3'));\nENDSEC;\nDATA;\n\
#1=IFCPROJECT('0000000000000000000001',$,'Old',$,$,$,$,$,$);\n";
    Model::from_bytes(format!("{head}{lines}ENDSEC;\nEND-ISO-10303-21;\n").into_bytes()).unwrap()
}

/// The XER tables of `m`.
fn xer_tables(m: &Model, o: Options) -> std::collections::BTreeMap<String, Vec<std::collections::BTreeMap<String, String>>> {
    let (b, _) = convert_bytes(m, &Options { format: Some(Format::Xer), ..o }).unwrap();
    xer(&String::from_utf8(b).unwrap())
}

/// A date that names itself is no date (it used to overflow the stack, which ends the process).
#[test]
fn xer_date_that_refers_to_itself_is_missing() {
    let m = ifc2x3(
        "#10=IFCTASK('0000000000000000000010',$,'Dig',$,$,'T1',$,$,.F.,$);\n\
#20=IFCSCHEDULETIMECONTROL('0000000000000000000020',$,$,$,$,$,$,$,#30,$,$,$,#31,$,$,$,$,$,$,$,$,$,$);\n\
#30=IFCDATEANDTIME(#30,$);\n#31=IFCDATEANDTIME(#32,$);\n#32=IFCDATEANDTIME(#31,$);\n\
#21=IFCRELASSIGNSTASKS('0000000000000000000021',$,$,$,(#10),$,$,#20);\n",
    );
    assert_eq!(xer_tables(&m, opts())["TASK"][0]["target_drtn_hr_cnt"], "8", "the default duration");
}

/// IFC2X3 assigns tasks to their schedule with IfcRelAssignsTasks, a subtype of IfcRelAssignsToControl.
#[test]
fn xer_ifc2x3_tasks_are_under_their_work_schedule() {
    let m = ifc2x3(
        "#5=IFCWORKSCHEDULE('0000000000000000000005',$,'Construction',$,$,'WS1',$,$,$,$,$,$,$,$,$);\n\
#10=IFCTASK('0000000000000000000010',$,'Dig',$,$,'T1',$,$,.F.,$);\n\
#21=IFCRELASSIGNSTASKS('0000000000000000000021',$,$,$,(#10),$,#5,$);\n",
    );
    let t = xer_tables(&m, opts());
    let names: Vec<&str> = t["PROJWBS"].iter().map(|w| w["wbs_name"].as_str()).collect();
    assert_eq!(names, ["Old", "Construction"]);
    assert_eq!(t["TASK"][0]["wbs_id"], t["PROJWBS"][1]["wbs_id"]);
}

/// A finish without a time is the end of that work day, as its duration counts it.
#[test]
fn xer_date_only_finish_is_the_end_of_the_day() {
    let m = ifc2x3(
        "#10=IFCTASK('0000000000000000000010',$,'Dig',$,$,'T1',$,$,.F.,$);\n\
#20=IFCSCHEDULETIMECONTROL('0000000000000000000020',$,$,$,$,$,$,$,#30,#31,$,$,#31,$,$,$,$,$,$,$,$,$,$);\n\
#30=IFCCALENDARDATE(4,3,2024);\n#31=IFCCALENDARDATE(8,3,2024);\n\
#21=IFCRELASSIGNSTASKS('0000000000000000000021',$,$,$,(#10),$,$,#20);\n",
    );
    let t = xer_tables(&m, opts());
    let dig = &t["TASK"][0];
    assert_eq!((dig["target_start_date"].as_str(), dig["target_end_date"].as_str(), dig["target_drtn_hr_cnt"].as_str()), ("2024-03-04 08:00", "2024-03-08 17:00", "40"));
    assert_eq!(dig["act_end_date"], "2024-03-08 17:00");
    assert_eq!(t["PROJECT"][0]["plan_end_date"], "2024-03-08 17:00");
    // a milestone has no duration: its dates stay as they are
    let m = ifc("#31=IFCTASK('0000000000000000000031',$,'Done',$,$,'M',$,$,$,.T.,$,#41,.CONSTRUCTION.);\n#41=IFCTASKTIME($,$,$,$,$,'2024-03-04','2024-03-04',$,$,$,$,$,$,$,$,$,$,$,$,$);\n");
    let t = xer_tables(&m, opts());
    assert_eq!((t["TASK"][0]["target_start_date"].as_str(), t["TASK"][0]["target_end_date"].as_str()), ("2024-03-04 08:00", "2024-03-04 08:00"));
}

/// Work calendars: a night shift, holidays of every year, a calendar of one task; what P6 cannot say is a warning.
#[test]
fn xer_work_calendars() {
    let m = ifc("\
#31=IFCTASK('0000000000000000000031',$,'Night',$,$,'N',$,$,$,.F.,$,#41,.CONSTRUCTION.);\n#41=IFCTASKTIME($,$,$,.WORKTIME.,'P2D','2024-12-23T22:00:00',$,$,$,$,$,$,$,$,$,$,$,$,$,$);\n\
#32=IFCTASK('0000000000000000000032',$,'Day',$,$,'D',$,$,$,.F.,$,#42,.CONSTRUCTION.);\n#42=IFCTASKTIME($,$,$,.WORKTIME.,'P1W','2024-12-23',$,$,$,$,$,$,$,$,$,$,$,$,$,$);\n\
#33=IFCRELSEQUENCE('0000000000000000000033',$,$,$,#31,#32,#34,.FINISH_START.,$);\n#34=IFCLAGTIME($,$,$,IFCDURATION('P1D'),.WORKTIME.);\n\
#50=IFCWORKCALENDAR('0000000000000000000050',$,'Night shift',$,$,$,(#51),(#60,#61,#62,#63),.THIRDSHIFT.);\n\
#51=IFCWORKTIME($,$,$,#52,$,$);\n#52=IFCRECURRENCEPATTERN(.WEEKLY.,$,(1,2,3,4,5),$,$,$,$,(#53));\n#53=IFCTIMEPERIOD('22:00:00','06:00:00');\n\
#60=IFCWORKTIME('Christmas',$,$,#64,$,$);\n#64=IFCRECURRENCEPATTERN(.YEARLY_BY_DAY_OF_MONTH.,(25,26),$,(12),$,$,$,$);\n\
#61=IFCWORKTIME('First Monday in May',$,$,#65,'2025-01-01','2025-12-31');\n#65=IFCRECURRENCEPATTERN(.YEARLY_BY_POSITION.,$,(1),(5),1,$,$,$);\n\
#62=IFCWORKTIME('Short night',$,$,#66,'2024-12-31','2024-12-31');\n#66=IFCRECURRENCEPATTERN(.DAILY.,$,$,$,$,$,$,(#67));\n#67=IFCTIMEPERIOD('23:00:00','24:00:00');\n\
#63=IFCWORKTIME('Every third month',$,$,#68,$,$);\n#68=IFCRECURRENCEPATTERN(.MONTHLY_BY_DAY_OF_MONTH.,(1),$,$,$,3,$,$);\n\
#54=IFCRELASSIGNSTOCONTROL('0000000000000000000054',$,$,$,(#31),$,#50);\n\
#55=IFCWORKCALENDAR('0000000000000000000055',$,'Nobody',$,$,$,(#51),$,$);\n");
    let (b, r) = convert_bytes(&m, &Options { format: Some(Format::Xer), ..opts() }).unwrap();
    let t = xer(&String::from_utf8(b).unwrap());
    let night = &t["CALENDAR"][1];
    assert_eq!((night["clndr_name"].as_str(), night["week_hr_cnt"].as_str(), night["default_flag"].as_str()), ("Night shift", "40", "N"));
    let data = &night["clndr_data"];
    assert!(data.contains("(0||2()( (0||0(s|22:00|f|00:00)())))"), "Monday starts at 22:00: {data}");
    assert!(data.contains("(0||7()( (0||0(s|00:00|f|06:00)())))"), "Friday's shift ends on Saturday: {data}");
    // 25 and 26 December of 2024 to 2026, the first Monday of May 2025 and New Year's Eve
    let exceptions = data.split("Exceptions").nth(1).unwrap();
    assert_eq!(exceptions.matches("(d|").count(), 3 * 2 + 1 + 1, "{data}");
    let task = |code: &str| t["TASK"].iter().find(|x| x["task_code"] == code).unwrap();
    assert_eq!((task("N")["clndr_id"].as_str(), task("D")["clndr_id"].as_str()), ("2", "1"));
    assert_eq!(task("N")["target_end_date"], "2024-12-27 06:00");
    assert_eq!((task("D")["target_drtn_hr_cnt"].as_str(), task("D")["target_end_date"].as_str()), ("40", "2024-12-27 17:00"));
    assert_eq!(t["PROJECT"][0]["clndr_id"], "1");
    assert!(r.warnings.iter().any(|w| w.starts_with("1 exception times")), "{:?}", r.warnings);
    assert!(r.warnings.iter().any(|w| w.starts_with("1 work calendars were left out: they are assigned to no task")), "{:?}", r.warnings);
}

/// Storeys that share a name stay apart when they are in different buildings.
#[test]
fn xer_elements_are_grouped_by_building_and_storey() {
    let lines = "\
#70=IFCBUILDING('0000000000000000000070',$,'Building A',$,$,$,$,$,.ELEMENT.,$,$,$);\n\
#71=IFCBUILDING('0000000000000000000071',$,'Building B',$,$,$,$,$,.ELEMENT.,$,$,$);\n\
#72=IFCBUILDINGSTOREY('0000000000000000000072',$,'Ground',$,$,$,$,$,.ELEMENT.,0.);\n\
#73=IFCBUILDINGSTOREY('0000000000000000000073',$,'Ground',$,$,$,$,$,.ELEMENT.,0.);\n\
#74=IFCRELAGGREGATES('0000000000000000000074',$,$,$,#1,(#70,#71));\n\
#75=IFCRELAGGREGATES('0000000000000000000075',$,$,$,#70,(#72));\n\
#76=IFCRELAGGREGATES('0000000000000000000076',$,$,$,#71,(#73));\n\
#80=IFCWALL('0000000000000000000080',$,'a',$,$,$,$,$,$);\n\
#81=IFCWALL('0000000000000000000081',$,'b',$,$,$,$,$,$);\n\
#90=IFCRELCONTAINEDINSPATIALSTRUCTURE('0000000000000000000090',$,$,$,(#80),#72);\n";
    let elements = Options { activities: Activities::Elements, types: vec!["IfcWall".into()], ..opts() };
    let m = ifc(&format!("{lines}#91=IFCRELCONTAINEDINSPATIALSTRUCTURE('0000000000000000000091',$,$,$,(#81),#73);\n"));
    let t = xer_tables(&m, elements.clone());
    let wbs: Vec<(&str, &str, &str)> = t["PROJWBS"].iter().map(|w| (w["wbs_id"].as_str(), w["parent_wbs_id"].as_str(), w["wbs_name"].as_str())).collect();
    assert_eq!(wbs, [("1", "", "Tower"), ("2", "1", "Building A"), ("3", "2", "Ground"), ("4", "1", "Building B"), ("5", "4", "Ground")]);
    assert_eq!((t["TASK"][0]["wbs_id"].as_str(), t["TASK"][1]["wbs_id"].as_str()), ("3", "5"));
    // elements in one building only: the storeys are under the project, as before
    let m = ifc(&format!("{lines}#91=IFCRELCONTAINEDINSPATIALSTRUCTURE('0000000000000000000091',$,$,$,(#81),#72);\n"));
    let t = xer_tables(&m, elements);
    let names: Vec<&str> = t["PROJWBS"].iter().map(|w| w["wbs_name"].as_str()).collect();
    assert_eq!(names, ["Tower", "Ground"]);
}

/// Run `work` and fail when it is not done in 20 seconds (it needs about one).
fn finishes(work: impl FnOnce() + Send + 'static) {
    let (done, wait) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        work();
        let _ = done.send(());
    });
    wait.recv_timeout(std::time::Duration::from_secs(20)).expect("the conversion failed or took too long");
}

#[test]
fn xer_many_tasks_with_the_same_code() {
    finishes(|| {
        // half of them summary tasks (WBS nodes), half activities
        let mut lines = String::new();
        for i in 0..40_000 {
            lines.push_str(&format!("#{}=IFCTASK('{i:0>22}',$,'t',$,$,'SAME',$,$,$,.F.,$,$,$);\n", 100 + i));
        }
        for i in 0..20_000 {
            lines.push_str(&format!("#{}=IFCRELNESTS('{:0>22}',$,$,$,#{},(#{}));\n", 100_000 + i, 100_000 + i, 100 + i, 20_100 + i));
        }
        let t = xer_tables(&ifc(&lines), opts());
        let codes: std::collections::BTreeSet<&str> = t["TASK"].iter().map(|x| x["task_code"].as_str()).collect();
        assert!(codes.len() == 20_000 && codes.contains("SAME") && codes.contains("SAME-2") && codes.contains("SAME-20000"));
        let nodes: std::collections::BTreeSet<&str> = t["PROJWBS"].iter().map(|x| x["wbs_short_name"].as_str()).collect();
        assert!(nodes.len() == 20_001 && nodes.contains("SAME-20000"));
    });
}

#[test]
fn xer_many_links_listed_backwards() {
    finishes(|| {
        let n = 60_000;
        let mut lines = String::new();
        for i in 0..n {
            lines.push_str(&format!("#{}=IFCTASK('{i:0>22}',$,'t',$,$,'T{i}',$,$,$,.F.,$,$,$);\n", 100 + i));
        }
        for i in (1..n).rev() {
            lines.push_str(&format!("#{}=IFCRELSEQUENCE('{:0>22}',$,$,$,#{},#{},$,.FINISH_START.,$);\n", 200_000 - i, 200_000 - i, 99 + i, 100 + i));
        }
        assert_eq!(xer_tables(&ifc(&lines), opts())["TASKPRED"].len(), n - 1, "no link closes a loop");
    });
}

/// STEP ids above 2^53 have no exact f64.
#[test]
fn large_step_ids_are_exact() {
    let m = ifc("#9007199254740992=IFCWALL('0000000000000000000080',$,'a',$,$,$,$,$,$);\n#9007199254740993=IFCWALL('0000000000000000000081',$,'b',$,$,$,$,$,$);\n");
    let walls = Options { types: vec!["IfcWall".into()], ..opts() };
    let (b, _) = convert_bytes(&m, &Options { format: Some(Format::Csv), ..walls.clone() }).unwrap();
    let rows = csv_rows(&String::from_utf8(b).unwrap());
    assert_eq!((rows[1][0].as_str(), rows[2][0].as_str()), ("9007199254740992", "9007199254740993"));
    let (_, r) = convert_bytes(&m, &Options { format: Some(Format::Sqlite), ..walls }).unwrap();
    assert_eq!(r.tables[0].rows, 2);
}

/// A 4 × 4 matrix, row by row.
type Mat = [[f64; 4]; 4];

fn mat_mul(a: &Mat, b: &Mat) -> Mat {
    std::array::from_fn(|r| std::array::from_fn(|c| (0..4).map(|k| a[r][k] * b[k][c]).sum()))
}

/// The geometry of one product of a GLB, in the scene's coordinates.
#[derive(Debug)]
struct Placed {
    triangles: usize,
    area: f64,
    /// Tells a mirrored copy wound the wrong way.
    signed_volume: f64,
    lo: [f64; 3],
    hi: [f64; 3],
}

/// The meshes under node `n` with their transforms, children included.
fn glb_meshes(g: &Json, n: usize, m: Mat, out: &mut Vec<(Mat, usize)>) {
    let node = &g["nodes"][n];
    let m = match node["matrix"].as_array() {
        // column-major
        Some(c) => mat_mul(&m, &std::array::from_fn(|r| std::array::from_fn(|k| c[k * 4 + r].as_f64().unwrap()))),
        None => m,
    };
    if let Some(mesh) = node["mesh"].as_u64() {
        out.push((m, mesh as usize));
    }
    for c in node["children"].as_array().into_iter().flatten() {
        glb_meshes(g, c.as_u64().unwrap() as usize, m, out);
    }
}

/// Per product of a GLB (by node name), its geometry with the node tree expanded.
fn glb_products(glb: &[u8]) -> std::collections::BTreeMap<String, Placed> {
    let jl = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let g: Json = serde_json::from_slice(&glb[20..20 + jl]).unwrap();
    let bin = &glb[20 + jl + 8..];
    let view = |acc: u64| {
        let a = &g["accessors"][acc as usize];
        let v = &g["bufferViews"][a["bufferView"].as_u64().unwrap() as usize];
        (v["byteOffset"].as_u64().unwrap_or(0) as usize, a["count"].as_u64().unwrap() as usize)
    };
    let f32_at = |o: usize| f32::from_le_bytes(bin[o..o + 4].try_into().unwrap()) as f64;
    let u32_at = |o: usize| u32::from_le_bytes(bin[o..o + 4].try_into().unwrap()) as usize;
    let id: Mat = std::array::from_fn(|r| std::array::from_fn(|c| if r == c { 1.0 } else { 0.0 }));
    let mut out = std::collections::BTreeMap::new();
    for root in g["scenes"][0]["nodes"].as_array().unwrap() {
        let r = root.as_u64().unwrap() as usize;
        let mut meshes = vec![];
        glb_meshes(&g, r, id, &mut meshes);
        let mut e = Placed { triangles: 0, area: 0.0, signed_volume: 0.0, lo: [f64::MAX; 3], hi: [f64::MIN; 3] };
        for (m, mesh) in meshes {
            // glTF: a node whose transform mirrors is drawn with its winding reversed
            let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0]) + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
            let order = if det < 0.0 { [0, 2, 1] } else { [0, 1, 2] };
            for p in g["meshes"][mesh]["primitives"].as_array().unwrap() {
                let (po, _) = view(p["attributes"]["POSITION"].as_u64().unwrap());
                let (io, ni) = view(p["indices"].as_u64().unwrap());
                let at = |i: usize| -> [f64; 3] {
                    let q = [f32_at(po + 12 * i), f32_at(po + 12 * i + 4), f32_at(po + 12 * i + 8)];
                    std::array::from_fn(|r| m[r][0] * q[0] + m[r][1] * q[1] + m[r][2] * q[2] + m[r][3])
                };
                for t in 0..ni / 3 {
                    let [a, b, c] = order.map(|k| at(u32_at(io + 4 * (3 * t + k))));
                    let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
                    let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                    e.triangles += 1;
                    e.area += 0.5 * (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                    e.signed_volume += (a[0] * n[0] + a[1] * n[1] + a[2] * n[2]) / 6.0;
                    for p in [a, b, c] {
                        for (k, x) in p.into_iter().enumerate() {
                            e.lo[k] = e.lo[k].min(x);
                            e.hi[k] = e.hi[k].max(x);
                        }
                    }
                }
            }
        }
        out.insert(g["nodes"][r]["name"].as_str().unwrap().to_string(), e);
    }
    out
}

#[test]
fn instances_keep_the_world_geometry() {
    // one mapped I-profile placed by four columns: as it is, turned, mirrored
    // (a left-handed mapping operator) and next to an own box (mesh and children)
    let m = ifc("#20=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-05,#21,$);
#21=IFCAXIS2PLACEMENT3D(#22,$,$);
#22=IFCCARTESIANPOINT((0.,0.,0.));
#23=IFCDIRECTION((0.,0.,1.));
#24=IFCDIRECTION((1.,0.,0.));
#25=IFCGEOMETRICREPRESENTATIONSUBCONTEXT('Body','Model',*,*,*,*,#20,$,.MODEL_VIEW.,$);
#26=IFCDIRECTION((0.,-1.,0.));
#30=IFCLOCALPLACEMENT($,#21);
#40=IFCISHAPEPROFILEDEF(.AREA.,$,$,200.,300.,10.,20.,12.,$,$);
#41=IFCEXTRUDEDAREASOLID(#40,#21,#23,3000.);
#42=IFCSHAPEREPRESENTATION(#25,'Body','SweptSolid',(#41));
#43=IFCREPRESENTATIONMAP(#21,#42);
#44=IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#22,$,$);
#45=IFCCARTESIANPOINT((40.,-30.,0.));
#46=IFCCARTESIANTRANSFORMATIONOPERATOR3D(#24,#26,#45,$,#23);
#50=IFCMAPPEDITEM(#43,#44);
#51=IFCSHAPEREPRESENTATION(#25,'Body','MappedRepresentation',(#50));
#52=IFCPRODUCTDEFINITIONSHAPE($,$,(#51));
#53=IFCMAPPEDITEM(#43,#46);
#54=IFCSHAPEREPRESENTATION(#25,'Body','MappedRepresentation',(#53));
#55=IFCPRODUCTDEFINITIONSHAPE($,$,(#54));
#56=IFCMAPPEDITEM(#43,#44);
#57=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,500.,500.,$);
#58=IFCEXTRUDEDAREASOLID(#57,#21,#23,200.);
#59=IFCSHAPEREPRESENTATION(#25,'Body','SweptSolid',(#56,#58));
#60=IFCPRODUCTDEFINITIONSHAPE($,$,(#59));
#61=IFCCARTESIANPOINT((1000.,0.,0.));
#62=IFCDIRECTION((0.,1.,0.));
#63=IFCAXIS2PLACEMENT3D(#61,#23,#62);
#64=IFCLOCALPLACEMENT(#30,#63);
#70=IFCCARTESIANPOINT((5000.,2000.,0.));
#72=IFCAXIS2PLACEMENT3D(#70,$,$);
#73=IFCLOCALPLACEMENT(#30,#72);
#101=IFCCOLUMN('0000000000000000000101',$,'C1',$,$,#30,#52,$,.COLUMN.);
#102=IFCCOLUMN('0000000000000000000102',$,'C2',$,$,#64,#52,$,.COLUMN.);
#103=IFCCOLUMN('0000000000000000000103',$,'C3',$,$,#73,#55,$,.COLUMN.);
#104=IFCCOLUMN('0000000000000000000104',$,'C4',$,$,#73,#60,$,.COLUMN.);
");
    let glb = |instances: usize| convert_bytes(&m, &Options { format: Some(Format::Glb), instances, ..opts() }).unwrap().0;
    let (copies, shared) = (glb_products(&glb(0)), glb_products(&glb(2)));
    assert_eq!(copies.len(), 4);
    assert_eq!(copies.keys().collect::<Vec<_>>(), shared.keys().collect::<Vec<_>>());
    for (k, a) in &copies {
        let b = &shared[k];
        assert_eq!(a.triangles, b.triangles, "{k}: triangles");
        assert!((a.area - b.area).abs() < 1e-6 * a.area, "{k}: area {a:?} {b:?}");
        // positive in both: the mirrored copy is wound outward too (f32 positions, measured from the origin)
        assert!(a.signed_volume > 0.0 && (a.signed_volume - b.signed_volume).abs() < 1e-4 * a.signed_volume, "{k}: signed volume {a:?} {b:?}");
        assert!((0..3).all(|i| (a.lo[i] - b.lo[i]).abs() < 1e-5 && (a.hi[i] - b.hi[i]).abs() < 1e-5), "{k}: bounds {a:?} {b:?}");
    }
    // the profile is written once: the shared file holds one mesh for it, placed four times
    let jl = |b: &[u8]| u32::from_le_bytes(b[12..16].try_into().unwrap()) as usize;
    let (a, b) = (glb(0), glb(2));
    let ga: Json = serde_json::from_slice(&a[20..20 + jl(&a)]).unwrap();
    let gb: Json = serde_json::from_slice(&b[20..20 + jl(&b)]).unwrap();
    assert_eq!(ga["meshes"].as_array().unwrap().len(), 4);
    assert_eq!(gb["meshes"].as_array().unwrap().len(), 2, "the profile and C4's box");
    assert_eq!(gb["nodes"].as_array().unwrap().iter().filter(|n| n["matrix"].is_array()).count(), 4);
    assert!(b.len() < a.len());
    // every file of a split output has the meshes it places
    let d = scratch("instances-split");
    let r = convert_file(&m, &d.join("s.glb"), &Options { instances: 2, split_bytes: Some(1), ..opts() }).unwrap();
    assert_eq!(r.files.len(), 4);
    for f in &r.files {
        let p = glb_products(&std::fs::read(f).unwrap());
        assert_eq!(p.len(), 1);
        assert!(p.values().all(|e| e.triangles > 0));
    }
}

/// IFC2X3 has no IfcDuctSegment: an IfcFlowSegment typed by IfcDuctSegmentType
/// stands for it, in tables and in 3D, and the other flow segments stay out.
#[test]
fn ifc4_classes_select_ifc2x3_stand_ins() {
    let d = scratch("stand-ins");
    for f in ["mep_ifc2x3", "mep_ifc4"] {
        let m = Model::open(data(&format!("{f}.ifc"))).unwrap();
        let ducts = |types: &[&str]| Options { types: types.iter().map(|t| t.to_string()).collect(), ..opts() };
        let g = convert_file(&m, &d.join(format!("{f}.stl")), &ducts(&["IfcDuctSegment"])).unwrap();
        assert_eq!(g.geometry.as_ref().unwrap().products, 2, "{f}");
        // the generic class with it: every flow segment with a shape (the untyped one has none)
        let all = convert_file(&m, &d.join(format!("{f}-all.stl")), &ducts(&["IfcDuctSegment", "IfcFlowSegment"])).unwrap();
        assert_eq!(all.geometry.as_ref().unwrap().products, if f == "mep_ifc2x3" { 4 } else { 2 }, "{f}");
        convert_file(&m, &d.join(format!("{f}.csv")), &Options { activities: Activities::Elements, ..ducts(&["IfcDuctSegment"]) }).unwrap();
        let rows = csv_rows(&std::fs::read_to_string(d.join(format!("{f}.csv"))).unwrap());
        let tags: Vec<&str> = rows[1..].iter().map(|r| r[rows[0].iter().position(|c| c == "tag").unwrap()].as_str()).collect();
        assert_eq!(tags, ["SA-01", "SA-02"], "{f}");
    }
}

/// A property with integers that a real would round is a text column.
#[test]
fn long_integers_keep_their_digits() {
    let m = ifc("#100=IFCWALL('0000000000000000000100',$,'W',$,$,$,$,$,$);\n\
#40=IFCPROPERTYSINGLEVALUE('Code',$,IFCINTEGER(9007199254740993),$);\n\
#41=IFCPROPERTYSET('0000000000000000000041',$,'S',$,(#40));\n\
#42=IFCRELDEFINESBYPROPERTIES('0000000000000000000042',$,$,$,(#100),#41);\n");
    for format in [Format::Csv, Format::Json] {
        let (b, _) = convert_bytes(&m, &Options { format: Some(format), ..opts() }).unwrap();
        let text = String::from_utf8(b).unwrap();
        assert!(text.contains("9007199254740993"), "{format:?}: {text}");
    }
}
