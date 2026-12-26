//! Cases from the IfcOpenShell issue tracker that need more than geometry:
//! properties, filters, edits, colours, clashes, schedules, validation, IDS.
//! Geometry is in `crates/ifcnext-core/tests/ifcopenshell_issues.rs`, which
//! also holds the fixtures and explains `#[ignore = "known bug: ..."]`.
//!
//! ```text
//! cargo test -p ifcnext-cli --test ifcopenshell_issues -- --ignored
//! ```
mod common;

use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn data(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ifcnext-core/tests/fixtures/ifcopenshell").join(format!("{name}.ifc"))
}

/// An empty folder of this test, removed at its end.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("ifcnext_ios_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Exit code, output and messages of `ifcnext --no-index ARGS`.
fn run<S: AsRef<std::ffi::OsStr>>(args: &[S]) -> (i32, String, String) {
    let o = common::ifcnext().arg("--no-index").args(args).output().unwrap();
    (o.status.code().unwrap_or(-1), String::from_utf8(o.stdout).unwrap(), String::from_utf8_lossy(&o.stderr).into_owned())
}

fn on(command: &str, file: &Path, more: &[&str]) -> (i32, String, String) {
    let mut args = vec![command.to_string(), file.display().to_string()];
    args.extend(more.iter().map(|s| (*s).to_string()));
    run(&args)
}

/// The properties of the first element of `name` that has any.
fn props(name: &str) -> Value {
    let (code, out, err) = on("props", &data(name), &[]);
    assert_eq!(code, 0, "{err}");
    serde_json::from_str::<Value>(&out).unwrap()[0]["properties"].take()
}

/// Names of the elements of type `ty` that match `filter`.
fn found(name: &str, ty: &str, filter: &str) -> Vec<String> {
    let (_, out, err) = on("elements", &data(name), &["-t", ty, "-w", filter, "-f", "json"]);
    let rows: Value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}{err}"));
    rows.as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap_or("").to_string()).collect()
}

// ---------------------------------------------------- properties and filters

#[test]
fn issues_7921_6330_7774_property_kinds() {
    let p = props("7921_property_kinds");
    assert_eq!(p["PX"]["Cplx: Inner"], json!(1.5), "inside an IfcComplexProperty");
    assert_eq!(p["PX"]["Name with space"], json!("v 1"));
    assert_eq!(p["PX"]["Enum"], json!(["INSITU", "PRINTED"]));
    assert_eq!(p["PX"]["Bnd"], json!({"upper": 5, "lower": 1, "set_point": 3}));
    // both sets of an IfcPropertySetDefinitionSet
    assert_eq!((&p["P1"]["A"], &p["P2"]["B"]), (&json!("a1"), &json!("b1")));
}

#[test]
fn issues_8129_8100_9352_7774_filters() {
    let hits = |f: &str| found("7921_property_kinds", "IfcWall", f).len();
    // one of two chosen values: contained, not equal
    assert_eq!((hits("PX.Enum=INSITU"), hits("PX.Enum~INSITU")), (0, 1));
    assert_eq!((hits("PX.BoolT=TRUE"), hits("PX.BoolT=true"), hits("PX.BoolF=False")), (1, 1, 1));
    assert_eq!((hits("name!=W"), hits("name!=Z")), (0, 1));
    assert_eq!(hits("PX.Name with space=v 1"), 1);
}

#[test]
fn issue_2041_complex_quantity() {
    assert_eq!(props("2041_complex_quantity")["Qto_X"], json!({"Layer1: Width": 0.2, "N": 4}));
}

#[test]
fn issues_9292_9278_2207_units_of_quantities() {
    let d = Dir::new("units");
    let csv = d.file("p.csv");
    let (code, _, err) = on("convert", &data("9292_units"), &[csv.to_str().unwrap(), "--tables", "properties"]);
    assert_eq!(code, 0, "{err}");
    let csv = std::fs::read_to_string(csv).unwrap();
    // 1000 dm³, 1000 cm², 2 tonnes, 3 ft and 120 km/h, in the units of the project like every
    // other value, or the SI one when it has none for the kind
    for line in ["Qto_X,V,1,1,m³", "Qto_X,A,0.1,0.1,m²", "Qto_X,M,2000,2000,kg", "Qto_X,L,0.9144,0.9144,m", "PV,Speed,33.3333333333333,33.3333333333333,m/s"] {
        assert!(csv.contains(line), "no {line} in\n{csv}");
    }
}

#[test]
fn issues_8430_3499_2483_2043_text() {
    let (_, out, _) = on("elements", &data("8430_strings"), &["-t", "IfcWall", "-f", "json"]);
    let rows: Value = serde_json::from_str(&out).unwrap();
    let names: Vec<_> = rows.as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Plácémént Ñ", "éñ é é \u{1F600} it's \\", "tab\there\nnewline", "\u{2} \u{1f} ctrl"]);
}

/// Text in Latin-1, which a STEP file must not hold but some do.
#[test]
fn issue_8430_latin_1() {
    let d = Dir::new("latin1");
    let text = std::fs::read_to_string(data("8430_strings")).unwrap().replace('\u{1F600}', "");
    let f = d.file("latin1.ifc");
    std::fs::write(&f, text.chars().map(|c| u8::try_from(u32::from(c)).unwrap()).collect::<Vec<u8>>()).unwrap();
    let (_, out, _) = on("elements", &f, &["-t", "IfcWall", "-f", "csv"]);
    assert!(out.contains("Plácémént Ñ"), "{out}");
}

#[test]
fn issue_9334_relations_that_run_in_a_circle() {
    let (code, out, _) = on("tree", &data("9334_cyclic_relations"), &[]);
    assert_eq!(code, 0);
    assert_eq!(out.matches("IFCWALL").count(), 1, "{out}");
}

/// A product without a GlobalId is an element like the others.
#[test]
fn issues_9600_9830_products_without_a_valid_guid() {
    let d = Dir::new("guid");
    let f = d.file("m.ifc");
    for guid in ["$", "''", "'short'", "'*vctVUKr0kugbFTf53P60'"] {
        let text = std::fs::read_to_string(data("9600_blank_guid_product")).unwrap().replace("PROXY($,", &format!("PROXY({guid},"));
        std::fs::write(&f, text).unwrap();
        let (_, out, _) = on("elements", &f, &["-t", "IfcBuildingElementProxy", "-f", "json"]);
        assert!(out.contains("\"id\":60"), "{guid}: {out}");
        let (_, _, err) = on("convert", &f, &[d.file("o.glb").to_str().unwrap()]);
        assert!(err.starts_with("1 products"), "{guid}: {err}");
        // rules see its attributes too
        let (code, out, err) = on("validate", &f, &["--rule", "IfcBuildingElementProxy: [Name]='x'"]);
        assert!(code == 0 && out.contains("1/1 passed"), "{guid}: {out}{err}");
    }
    // and it can be repaired, and given properties
    let after = edited(
        "9600_blank_guid_product",
        &json!([{"op": "set_property", "element": 60, "pset": "PX", "name": "A", "value": 1}, {"op": "set_attribute", "element": 60, "attribute": "GlobalId", "value": "0YvctVUKr0kugbFTf53P60"}]),
    );
    assert!(after.contains("PROXY('0YvctVUKr0kugbFTf53P60'") && after.contains("IFCPROPERTYSET("), "{after}");
}

#[test]
fn issue_10307_unknown_is_a_value() {
    assert_eq!(props("7921_property_kinds")["PX"]["LogU"], json!("UNKNOWN"));
}

#[test]
fn property_kinds_that_are_left_out() {
    let p = props("2041_complex_quantity");
    assert_eq!(p["PX"], json!({"Ref": "#81", "Tab": {"defining": [1], "defined": [3]}}));
}

#[test]
fn issue_9583_lining_and_panel_properties() {
    let p = props("9583_door_lining");
    assert_eq!(p["Lining"], json!({"LiningDepth": 0.05, "LiningThickness": 0.02}));
    assert_eq!(p["Panel"], json!({"PanelDepth": 0.04, "PanelOperation": "SWINGING", "PanelWidth": 1, "PanelPosition": "MIDDLE"}));
}

#[test]
fn issue_10523_filter_by_classification() {
    assert_eq!(found("10523_classification", "IfcPump", "classification=Pr_65_53"), ["P-01"]);
    assert_eq!(found("10523_classification", "IfcPump", "classification!=Pr_65_53"), ["P-02", "P-03"]);
}

// ---------------------------------------------------------------- edits

/// The file after `ops`.
fn edited(name: &str, ops: &Value) -> String {
    static RUNS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let run = RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let d = Dir::new(&format!("edit_{name}_{run}"));
    let (spec, out) = (d.file("ops.json"), d.file("out.ifc"));
    std::fs::write(&spec, ops.to_string()).unwrap();
    let (code, _, err) = on("edit", &data(name), &[spec.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert_eq!(code, 0, "{err}");
    std::fs::read_to_string(out).unwrap()
}

/// Numbers that nobody touched stay as they were written; new ones are exact.
#[test]
fn issues_7696_10085_6776_numbers_are_not_rewritten() {
    let before = std::fs::read_to_string(data("7696_numbers")).unwrap();
    let after = edited("7696_numbers", &json!([{"op": "set_property", "element": 60, "pset": "PX", "name": "A", "value": 320.15}]));
    assert_eq!(after, before.replace("IFCREAL(0.1)", "IFCREAL(320.15)"));
}

#[test]
fn issues_9299_9165_delete_parts_of_an_assembly() {
    let after = edited("9334_cyclic_relations", &json!([{"op": "delete_element", "ids": [61, 60, 61]}]));
    assert!(!after.contains("IFCWALL") && !after.contains("IFCELEMENTASSEMBLY"), "{after}");
    assert!(!after.contains(",());"), "a relation without members is left: {after}");
}

#[test]
fn issue_5195_set_a_property_with_a_list() {
    let after = edited("7921_property_kinds", &json!([{"op": "set_property", "element": 60, "pset": "PX", "name": "Lst", "value": [1, 2, 3]}]));
    assert!(after.contains("IFCPROPERTYLISTVALUE('Lst',$,(IFCINTEGER(1),IFCINTEGER(2),IFCINTEGER(3)),$)"), "{after}");
}

/// A property keeps its kind, its measure and its unit.
#[test]
fn issue_5195_a_property_keeps_its_kind() {
    let set = |name: &str, value: Value| edited("7921_property_kinds", &json!([{"op": "set_property", "element": 60, "pset": "PX", "name": name, "value": value}]));
    for (name, value, want) in [
        ("Enum", json!("INSITU"), "IFCPROPERTYENUMERATEDVALUE('Enum',$,(IFCLABEL('INSITU')),$)"),
        ("Enum", json!(["PRINTED", "INSITU"]), "IFCPROPERTYENUMERATEDVALUE('Enum',$,(IFCLABEL('PRINTED'),IFCLABEL('INSITU')),$)"),
        ("Lst", json!([1, 2.5]), "IFCPROPERTYLISTVALUE('Lst',$,(IFCREAL(1.),IFCREAL(2.5)),$)"),
        ("Bnd", json!({"upper": 7, "set_point": null}), "IFCPROPERTYBOUNDEDVALUE('Bnd',$,IFCLENGTHMEASURE(7.),IFCLENGTHMEASURE(1.),$,$)"),
        ("New", json!(["a", "b"]), "IFCPROPERTYLISTVALUE('New',$,(IFCLABEL('a'),IFCLABEL('b')),$)"),
        ("New", json!({"type": "IfcLengthMeasure", "lower": 1, "upper": 2}), "IFCPROPERTYBOUNDEDVALUE('New',$,IFCLENGTHMEASURE(2.),IFCLENGTHMEASURE(1.),$,$)"),
        ("New", json!({"type": "IfcLengthMeasure", "value": [1, 2]}), "IFCPROPERTYLISTVALUE('New',$,(IFCLENGTHMEASURE(1.),IFCLENGTHMEASURE(2.)),$)"),
        ("BoolT", json!(false), "IFCPROPERTYSINGLEVALUE('BoolT',$,IFCBOOLEAN(.F.),$)"),
    ] {
        let after = set(name, value);
        assert!(after.contains(want), "{want} is not in {after}");
    }
    // one number is no range
    let d = Dir::new("edit_refused");
    let spec = d.file("ops.json");
    std::fs::write(&spec, json!([{"op": "set_property", "element": 60, "pset": "PX", "name": "Bnd", "value": 4}]).to_string()).unwrap();
    let (code, _, err) = on("edit", &data("7921_property_kinds"), &[spec.to_str().unwrap(), "-o", d.file("out.ifc").to_str().unwrap()]);
    assert!(code != 0 && err.contains("IFCPROPERTYBOUNDEDVALUE"), "{err}");
}

// ---------------------------------------------------------------- 3D export

/// The JSON part of the GLB of `name`.
fn glb(name: &str) -> Value {
    let d = Dir::new(&format!("glb_{name}"));
    let out = d.file("o.glb");
    let (code, _, err) = on("convert", &data(name), &[out.to_str().unwrap()]);
    assert_eq!(code, 0, "{err}");
    let b = std::fs::read(out).unwrap();
    let n = u32::from_le_bytes(b[12..16].try_into().unwrap()) as usize;
    serde_json::from_slice(&b[20..20 + n]).unwrap()
}

fn colour(name: &str) -> Vec<f64> {
    let g = glb(name);
    let c = &g["materials"][0]["pbrMetallicRoughness"]["baseColorFactor"];
    c.as_array().unwrap_or_else(|| panic!("no colour in {g}")).iter().map(|v| (v.as_f64().unwrap() * 1e4).round() / 1e4).collect()
}

#[test]
fn issues_2509_10111_5093_10020_colours() {
    for name in ["2509_diffuse_factor", "10111_two_material_styles", "5093_material_profile_set", "10020_mapped_item_style"] {
        assert_eq!(colour(name), [0.8, 0.7, 0.6, 1.0], "{name}");
    }
}

/// A specular exponent of 0 must not make a `null` in the GLB.
#[test]
fn issues_8073_6854_specular_exponent_of_zero() {
    assert_eq!(colour("8073_specular_zero"), [0.8, 0.7, 0.6, 0.8]);
    assert!(glb("8073_specular_zero")["materials"][0]["pbrMetallicRoughness"]["roughnessFactor"].is_number());
}

/// One colour in three styles: each is a material with its name and roughness.
#[test]
fn issue_6854_names_and_roughness() {
    let g = glb("6854_finish");
    let got: Vec<_> = g["materials"].as_array().unwrap().iter().map(|m| (m["name"].as_str(), m["pbrMetallicRoughness"]["roughnessFactor"].as_f64().unwrap())).collect();
    // (2 / (30 + 2)) ^ 1/4: the roughness with the highlight of the exponent
    assert_eq!(got, [(Some("Glazed \"tile\""), 0.25), (Some("Plaster"), 0.5), (None, 1.0)]);
}

#[test]
fn issues_438_651_output_paths() {
    let d = Dir::new("paths");
    let input = data("2509_diffuse_factor");
    let (code, _, err) = on("convert", &input, &[d.file("missing/o.obj").to_str().unwrap()]);
    assert!(code == 2 && err.contains("missing"), "{code} {err}");
    let out = d.file("二重.obj");
    assert_eq!(on("convert", &input, &[out.to_str().unwrap()]).0, 0);
    assert!(out.exists() && d.file("二重.mtl").exists());
}

#[test]
fn issue_5093_colour_of_the_material_of_the_type() {
    assert_eq!(colour("5093_material_of_type"), [0.8, 0.7, 0.6, 1.0]);
}

#[test]
fn issue_2824_indexed_colour_map() {
    let g = glb("2824_indexed_colour_map");
    let coloured = &g["meshes"][0]["primitives"][0]["attributes"]["COLOR_0"];
    assert!(coloured.is_number() || g["materials"].as_array().unwrap().len() == 2, "{g}");
}

#[test]
#[ignore = "missing feature: textures"]
fn issue_6702_texture() {
    let g = glb("6702_texture");
    assert!(g["meshes"][0]["primitives"][0]["attributes"]["TEXCOORD_0"].is_number(), "{g}");
}

/// Issue #6498 asks for .ifczip and ifcXML; this is the first.
#[test]
fn issue_6498_ifczip() {
    let d = Dir::new("zip");
    let f = d.file("a.ifczip");
    std::fs::write(&f, stored_zip("a.ifc", &std::fs::read(data("2509_diffuse_factor")).unwrap())).unwrap();
    let (code, _, err) = on("info", &f, &[]);
    assert_eq!(code, 0, "{err}");
}

/// A zip archive of one file that is not compressed.
fn stored_zip(name: &str, body: &[u8]) -> Vec<u8> {
    let crc = !body.iter().fold(!0u32, |c, b| (0..8).fold(c ^ u32::from(*b), |c, _| if c & 1 == 1 { c >> 1 ^ 0xEDB8_8320 } else { c >> 1 }));
    let (n, len) = (u16::try_from(name.len()).unwrap().to_le_bytes(), u32::try_from(body.len()).unwrap().to_le_bytes());
    // version, flags, method, time, date, CRC, sizes, length of the name, extra
    let entry = [&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0][..], &crc.to_le_bytes(), &len, &len, &n, &[0, 0]].concat();
    let mut z = [b"PK\x03\x04", &entry[..], name.as_bytes(), body].concat();
    let at = u32::try_from(z.len()).unwrap();
    z.extend([b"PK\x01\x02\x14\x00", &entry[..], &[0; 14], name.as_bytes()].concat());
    let size = u32::try_from(z.len()).unwrap() - at;
    z.extend([&b"PK\x05\x06\x00\x00\x00\x00\x01\x00\x01\x00"[..], &size.to_le_bytes(), &at.to_le_bytes(), &[0, 0]].concat());
    z
}

/// A file over 2 GiB. Writes 2.2 GB to the temporary folder.
#[test]
#[ignore = "slow: writes a file of 2.2 GB"]
fn issues_10119_9826_file_over_2_gib() {
    use std::io::Write;
    let d = Dir::new("big");
    let f = d.file("big.ifc");
    let text = std::fs::read_to_string(data("2509_diffuse_factor")).unwrap();
    let (head, tail) = text.rsplit_once("ENDSEC;").unwrap();
    let mut w = std::io::BufWriter::new(std::fs::File::create(&f).unwrap());
    w.write_all(head.as_bytes()).unwrap();
    let pad = "x".repeat(1000);
    let n = 2_200_000_000_u64 / 1050;
    for i in 1000..1000 + n {
        writeln!(w, "#{i}=IFCPROPERTYSINGLEVALUE('P{i}','{pad}',$,$);").unwrap();
    }
    write!(w, "#{}=IFCWALL('0YvctVUKr0kugbFTf53P99',$,'last',$,$,#30,#51,$,$);\nENDSEC;{tail}", 1000 + n).unwrap();
    w.into_inner().unwrap().sync_all().unwrap();
    assert!(std::fs::metadata(&f).unwrap().len() > 1 << 31);
    let (_, out, err) = on("elements", &f, &["-t", "IfcWall"]);
    assert!(out.contains("last"), "{out}{err}");
}

// ------------------------------------------------------- clashes, schedules

#[test]
fn issues_4594_7178_walls_on_one_axis() {
    let (code, out, _) = on("clash", &data("4594_aligned_walls"), &[]);
    assert!(code == 0 && out.contains("-0.050 m"), "{out}");
    let (code, out, _) = on("clash", &data("4594_touching_walls"), &[]);
    assert!(code == 1 && out.contains("0 clashes"), "{out}");
}

/// The rows of table `name` of an XER file.
fn xer(text: &str, name: &str) -> Vec<Vec<String>> {
    let table = text.split("%T\t").find(|t| t.starts_with(name)).unwrap();
    table.lines().filter(|l| l.starts_with("%R")).map(|l| l.split('\t').skip(1).map(str::to_string).collect()).collect()
}

fn schedule() -> String {
    let d = Dir::new(&format!("xer_{:?}", std::thread::current().id()));
    let out = d.file("s.xer");
    let (code, _, err) = on("convert", &data("8245_work_calendar"), &[out.to_str().unwrap()]);
    assert_eq!(code, 0, "{err}");
    std::fs::read_to_string(out).unwrap()
}

/// Two days are 18 hours, as the calendar of the schedule has 9 hours a day.
#[test]
fn issues_6834_8245_milestones_and_hours() {
    let text = schedule();
    let tasks = xer(&text, "TASK");
    let hours: Vec<_> = tasks.iter().map(|t| (t[14].as_str(), t[10].as_str(), t[18].as_str())).collect();
    assert_eq!(hours, [("A", "TT_Task", "5"), ("B", "TT_Task", "5"), ("C", "TT_Task", "18"), ("MS", "TT_Mile", "0"), ("MS2", "TT_Mile", "0")]);
    assert_eq!(xer(&text, "TASKPRED").len(), 3);
}

/// 07:00 to 12:00 and 13:00 to 17:00, closed on 25 December: 5 hours on the 24th end at noon,
/// 5 more on Monday the 28th.
#[test]
fn issues_9128_9134_8245_work_calendar() {
    let text = schedule();
    let calendars = xer(&text, "CALENDAR");
    let names: Vec<_> = calendars.iter().map(|c| (c[2].as_str(), c[7].as_str(), c[8].as_str())).collect();
    assert_eq!(names, [("Standard 5 Day Workweek", "8", "40"), ("Cal", "9", "45")]);
    let data = calendars[1].last().unwrap();
    assert!(data.contains("(0||2()( (0||0(s|07:00|f|12:00)()) (0||1(s|13:00|f|17:00)())))"), "{data}");
    // 25 December 2026 as a day number
    assert!(data.contains("(0||Exceptions()( (0||0(d|46381)())))"), "{data}");
    let tasks = xer(&text, "TASK");
    assert!(tasks.iter().all(|t| t[3] == "2"), "on the calendar of their work schedule: {tasks:?}");
    assert_eq!((tasks[0][36].as_str(), tasks[0][37].as_str()), ("2026-12-24 07:00", "2026-12-24 12:00"));
}

// ---------------------------------------------------------------- validation

fn schema(name: &str) -> (i32, String) {
    let (code, out, _) = on("validate", &data(name), &["--schema"]);
    (code, out)
}

#[test]
fn issues_7501_6421_5752_no_false_alarm() {
    for name in ["7501_empty_list_values", "6421_enumeration", "5752_count_integer"] {
        let (code, out) = schema(name);
        assert_eq!(code, 0, "{name}: {out}");
    }
}

#[test]
fn issues_6421_5752_9165_4499_9600_real_mistakes() {
    for (name, rule) in [
        ("6421_enumeration_wrong", "IFCPROPERTYENUMERATEDVALUE.WR21"),
        ("5752_count_real", "IFCQUANTITYCOUNT.CountValue"),
        ("9165_empty_aggregates", "IFCRELAGGREGATES.RelatedObjects"),
        ("10595_duplicate_guid", "IFCROOT.UR1"),
        ("9600_blank_guid_product", "IFCROOT.GlobalId"),
    ] {
        let (code, out) = schema(name);
        assert!(code == 1 && out.contains(rule), "{name}: {out}");
    }
}

#[test]
fn issue_10595_duplicate_guid_in_a_plain_check() {
    let (code, out, _) = on("validate", &data("10595_duplicate_guid"), &[]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("is already used by #"), "{out}");
}

/// Objects without a GlobalId, or with one no program can read.
#[test]
fn issue_4499_missing_and_wrong_guids_in_a_plain_check() {
    let d = Dir::new("guids");
    let ifc = d.file("m.ifc");
    let wall = |id: u32, guid: &str| format!("#{id}=IFCWALL({guid},$,'W',$,$,$,$,$,$);\n");
    let data = wall(1, "$") + &wall(2, "'too short'") + &wall(3, "'0YvctVUKr0kugbFTf53P60'") + &wall(4, "'0YvctVUKr0kugbFTf53P60'");
    std::fs::write(&ifc, format!("ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n{data}ENDSEC;\nEND-ISO-10303-21;\n")).unwrap();
    let (code, out, _) = on("validate", &ifc, &[]);
    assert_eq!(code, 1, "{out}");
    let expected = "#1: no GlobalId\n#2: \"too short\" is not a valid GlobalId\n#4: GlobalId \"0YvctVUKr0kugbFTf53P60\" is already used by #3\n4 entities checked, 3 problem(s)\n";
    assert_eq!(out, expected);
}

// ---------------------------------------------------------------- IDS

const WALL: &str = "<entity><name><simpleValue>IFCWALL</simpleValue></name></entity>";
const REQUIRED: &str = r#"minOccurs="1" maxOccurs="unbounded""#;

/// A property `A` of the set `PX`.
fn property(kind: &str, value: &str) -> String {
    format!(r#"<property dataType="{kind}"><propertySet><simpleValue>PX</simpleValue></propertySet><baseName><simpleValue>A</simpleValue></baseName><value><simpleValue>{value}</simpleValue></value></property>"#)
}

/// The model with `lines` added to its data, checked against one specification.
fn ids(test: &str, unit: &str, lines: &str, occurs: &str, applies: &str, requires: &str) -> (i32, String) {
    let d = Dir::new(&format!("ids_{test}"));
    let (ifc, rules) = (d.file("m.ifc"), d.file("r.ids"));
    let model = format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('m.ifc','2026-12-25T00:00:00',(''),(''),'','','');\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
         #1=IFCPROJECT('0YvctVUKr0kugbFTf53O9L',$,'p',$,$,$,$,$,#10);\n#10=IFCUNITASSIGNMENT((#11));\n#11=IFCSIUNIT(*,.LENGTHUNIT.,{unit},.METRE.);\n{lines}\nENDSEC;\nEND-ISO-10303-21;\n"
    );
    std::fs::write(&ifc, model).unwrap();
    let text = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><ids xmlns="http://standards.buildingsmart.org/IDS" xmlns:xs="http://www.w3.org/2001/XMLSchema"><info><title>t</title></info><specifications><specification name="s" ifcVersion="IFC4"><applicability {occurs}>{applies}</applicability><requirements>{requires}</requirements></specification></specifications></ids>"#
    );
    std::fs::write(&rules, text).unwrap();
    let (code, out, err) = on("validate", &ifc, &["-r", rules.to_str().unwrap()]);
    (code, out + &err)
}

/// A wall whose property `PX.A` has this value.
fn wall(value: &str) -> String {
    format!("#60=IFCWALL('0YvctVUKr0kugbFTf53P60',$,'W',$,$,$,$,$,$);\n#61=IFCPROPERTYSET('0YvctVUKr0kugbFTf53P61',$,'PX',$,(#70));\n#62=IFCRELDEFINESBYPROPERTIES('0YvctVUKr0kugbFTf53P62',$,$,$,(#60),#61);\n#70=IFCPROPERTYSINGLEVALUE('A',$,{value},$);")
}

#[test]
fn issues_9856_7245_ids_values_and_their_types() {
    for (i, (value, kind, wanted, code)) in [
        ("IFCBOOLEAN(.T.)", "IFCBOOLEAN", "FALSE", 2),
        ("IFCBOOLEAN(.F.)", "IFCBOOLEAN", "false", 0),
        ("IFCLABEL('1')", "IFCLABEL", "1", 0),
        ("IFCINTEGER(1)", "IFCINTEGER", "1", 0),
        ("IFCINTEGER(1)", "IFCLABEL", "1", 1),
    ]
    .into_iter()
    .enumerate()
    {
        let (got, out) = ids(&format!("types{i}"), "$", &wall(value), REQUIRED, WALL, &property(kind, wanted));
        assert_eq!(got, code, "{value} as {kind} {wanted}: {out}");
    }
}

#[test]
fn issue_10581_ids_attribute_in_the_unit_of_the_project() {
    let door = |w: &str| format!("#60=IFCDOOR('0YvctVUKr0kugbFTf53P60',$,'D',$,$,$,$,$,2000.,{w},$,$,$);");
    let applies = WALL.replace("WALL", "DOOR");
    let requires = r#"<attribute><name><simpleValue>OverallWidth</simpleValue></name><value><xs:restriction base="xs:double"><xs:minInclusive value="0.9"/></xs:restriction></value></attribute>"#;
    for (width, code) in [("800.", 1), ("1000.", 0)] {
        let (got, out) = ids(&format!("door{code}"), ".MILLI.", &door(width), REQUIRED, &applies, requires);
        assert_eq!(got, code, "{width} mm: {out}");
    }
}

#[test]
fn issue_10559_ids_value_with_a_derived_unit() {
    let speed = wall("IFCLINEARVELOCITYMEASURE(120.)").replace("120.),$)", "120.),#91)")
        + "\n#91=IFCDERIVEDUNIT((#92,#93),.LINEARVELOCITYUNIT.,$,$);\n#92=IFCDERIVEDUNITELEMENT(#94,1);\n#93=IFCDERIVEDUNITELEMENT(#95,-1);\n#94=IFCSIUNIT(*,.LENGTHUNIT.,.KILO.,.METRE.);\n#95=IFCCONVERSIONBASEDUNIT(#96,.TIMEUNIT.,'hour',#97);\n#96=IFCDIMENSIONALEXPONENTS(0,0,1,0,0,0,0);\n#97=IFCMEASUREWITHUNIT(IFCTIMEMEASURE(3600.),#98);\n#98=IFCSIUNIT(*,.TIMEUNIT.,$,.SECOND.);";
    let (code, out) = ids("speed", "$", &speed, REQUIRED, WALL, &property("IFCLINEARVELOCITYMEASURE", "33.3333333"));
    assert_eq!(code, 0, "{out}");
}

#[test]
fn issues_7855_7856_ids_predefined_type_of_the_type() {
    let column = |own: &str, kind: &str| {
        format!("#60=IFCCOLUMN('0YvctVUKr0kugbFTf53P60',$,'C',$,$,$,$,$,$);\n#61=IFCCOLUMNTYPE('0YvctVUKr0kugbFTf53P61',$,'CT',$,$,$,$,$,{own},.{kind}.);\n#62=IFCRELDEFINESBYTYPE('0YvctVUKr0kugbFTf53P62',$,$,$,(#60),#61);")
    };
    let entity = |kind: &str| format!("<entity><name><simpleValue>IFCCOLUMN</simpleValue></name><predefinedType><simpleValue>{kind}</simpleValue></predefinedType></entity>");
    let name = "<attribute><name><simpleValue>Name</simpleValue></name></attribute>";
    for (i, (own, kind, asked)) in [("$", "PILASTER", "PILASTER"), ("'Foo'", "USERDEFINED", "USERDEFINED"), ("'Foo'", "USERDEFINED", "Foo")].into_iter().enumerate() {
        let (code, out) = ids(&format!("kind{i}"), "$", &column(own, kind), REQUIRED, &entity(asked), name);
        assert_eq!(code, 0, "{asked}: {out}");
    }
}

#[test]
fn issues_8046_9112_ids_nothing_applies() {
    let one_of = |names: &str| format!(r#"<entity><name><xs:restriction base="xs:string">{names}</xs:restriction></name></entity>"#);
    let (wall_or_column, column) = (one_of(r#"<xs:enumeration value="IFCWALL"/><xs:enumeration value="IFCCOLUMN"/>"#), one_of(r#"<xs:enumeration value="IFCCOLUMN"/>"#));
    assert_eq!(ids("entity", "$", &wall("$"), REQUIRED, &wall_or_column, &column).0, 1);
    // the XSD default of minOccurs is 1
    let door = WALL.replace("WALL", "DOOR");
    let name = "<attribute><name><simpleValue>Name</simpleValue></name></attribute>";
    for (i, (occurs, code)) in [("", 1), (r#"minOccurs="0" maxOccurs="unbounded""#, 0)].into_iter().enumerate() {
        assert_eq!(ids(&format!("occurs{i}"), "$", &wall("$"), occurs, &door, name).0, code, "{occurs:?}");
    }
}

/// An IDS file that breaks its own schema is an input error (2), not a model that fails (1).
#[test]
fn issue_9831_ids_without_a_property_name() {
    let empty = property("IFCLABEL", "1").replace("<simpleValue>A</simpleValue>", "<simpleValue></simpleValue>");
    let (code, out) = ids("empty", "$", &wall("IFCLABEL('1')"), REQUIRED, WALL, &empty);
    assert_eq!(code, 2, "{out}");
}

/// The element has reference 22, a child of 2: it is in class 2 as well.
#[test]
fn issue_10434_ids_classification_sub_reference() {
    let lines = wall("$") + "\n#80=IFCCLASSIFICATION($,$,$,'Foobar',$,$,$);\n#81=IFCCLASSIFICATIONREFERENCE($,'2','two',#80,$,$);\n#82=IFCCLASSIFICATIONREFERENCE($,'22','twenty two',#81,$,$);\n#83=IFCRELASSOCIATESCLASSIFICATION('0YvctVUKr0kugbFTf53P83',$,$,$,(#60),#82);";
    let requires = "<classification><value><simpleValue>2</simpleValue></value><system><simpleValue>Foobar</simpleValue></system></classification>";
    let (code, out) = ids("class", "$", &lines, REQUIRED, WALL, requires);
    assert_eq!(code, 0, "{out}");
}
