//! Runs the real `ifcnext` binary against the library's test fixtures.

mod common;

use std::path::PathBuf;
use std::process::Output;

fn data(name: &str) -> String {
    format!("{}/../ifcnext-core/tests/data/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn run(args: &[&str]) -> Output {
    common::ifcnext().args(args).output().expect("run ifcnext")
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn tmp(name: &str) -> PathBuf {
    // emptied once: the folder of an older run that had the same process id
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    let d = DIR.get_or_init(|| {
        let d = std::env::temp_dir().join(format!("ifcnext-cli-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    });
    d.join(name)
}

#[test]
fn info() {
    let o = run(&["info", &data("wall_opening.ifc"), "--top", "0"]);
    assert!(o.status.success());
    let s = stdout(&o);
    assert!(s.contains("schema        IFC4"));
    assert!(s.contains("length unit   0.001 m"));
    assert!(s.contains("IFCWALL"));
}

#[test]
fn validate() {
    assert!(run(&["validate", &data("geometry.ifc")]).status.success());
    let bad = run(&["validate", &data("broken.ifc")]);
    assert_eq!(bad.status.code(), Some(1));
    let s = stdout(&bad);
    assert!(s.contains("duplicate id #1"), "{s}");
    assert!(s.contains("dangling reference #99"), "{s}");
    assert!(s.contains("3 problem(s)"), "{s}");
}

/// IFClite issue 5532: a file cut off after a whole statement had no problem.
#[test]
fn a_cut_off_file_is_a_problem() {
    let whole = std::fs::read_to_string(data("wall_opening.ifc")).unwrap();
    let cut = tmp("cut_off.ifc");
    std::fs::write(&cut, &whole[..whole.rfind("\n#").unwrap()]).unwrap();
    let cut = cut.to_str().unwrap();
    let o = run(&["validate", cut]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stdout(&o).starts_with("the file does not end with END-ISO-10303-21;"), "{}", stdout(&o));
    let o = run(&["validate", cut, "--rule", "IfcProject: exists([Name])"]);
    assert!(String::from_utf8_lossy(&o.stderr).contains("may be cut off"));
    let o = run(&["convert", cut, tmp("cut_off.csv").to_str().unwrap()]);
    assert!(o.status.success() && String::from_utf8_lossy(&o.stderr).contains("may be cut off"), "{}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn validate_rules() {
    let f = data("wall_opening.ifc");
    // a passing and a failing rule: exit 1 only for the error-severity failure
    let o = run(&["validate", &f, "--rule", "IfcWall: [Name] =~ '^Wall'"]);
    assert!(o.status.success(), "{}", stdout(&o));
    assert!(stdout(&o).contains("PASS error   R01  IfcWall: [Name] =~ '^Wall'"), "{}", stdout(&o));
    let o = run(&["validate", &f, "--rule", "IfcWall: [Tag] is not null"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stdout(&o).contains("#100 IFCWALL"), "{}", stdout(&o));
    // a warning does not fail the run
    let rules = tmp("rules.json");
    std::fs::write(&rules, r#"[{"id": "W", "types": "IfcWall", "check": "false", "severity": "warning", "message": "{[Name]}!"}]"#).unwrap();
    let o = run(&["-f", "json", "validate", &f, "--rules", rules.to_str().unwrap()]);
    assert!(o.status.success());
    let v = json(&o);
    assert_eq!(v["rules"][0]["failures"][0]["message"], "Wall 'A'!");
    let o = run(&["-f", "csv", "validate", &f, "--rules", rules.to_str().unwrap(), "--rule", "IfcWall: false"]);
    let s = stdout(&o);
    assert_eq!(s.lines().filter(|l| l.starts_with("rule,")).count(), 1, "{s}");
    assert_eq!(s.lines().count(), 3, "{s}");
    let o = run(&["-f", "ndjson", "validate", &f, "--rule", "IfcWall: false"]);
    let line: serde_json::Value = serde_json::from_str(stdout(&o).lines().next().unwrap()).unwrap();
    assert_eq!((line["rule"].as_str(), line["id"].as_u64()), (Some("R01"), Some(100)));
    // --only and --severity choose rules
    let o = run(&["-f", "json", "validate", &f, "--rules", rules.to_str().unwrap(), "--severity", "error"]);
    assert_eq!(json(&o)["rules"].as_array().unwrap().len(), 0);
    // a mistake is reported with its place, before the model is read
    let o = run(&["validate", "missing.ifc", "--rule", "IfcWall: lenn([Name])"]);
    assert_eq!(o.status.code(), Some(2));
    let e = String::from_utf8_lossy(&o.stderr);
    assert!(e.contains("did you mean \"len\"") && e.contains("^^^^"), "{e}");
    // an IDS file is a rule set
    let ids = tmp("rules.ids");
    std::fs::write(
        &ids,
        r#"<ids xmlns="http://standards.buildingsmart.org/IDS" xmlns:xs="http://www.w3.org/2001/XMLSchema"><info><title>T</title></info><specifications>
<specification name="Walls are rated" ifcVersion="IFC4" identifier="FR"><applicability><entity><name><simpleValue>IFCWALL</simpleValue></name></entity></applicability>
<requirements><property><propertySet><simpleValue>Pset_WallCommon</simpleValue></propertySet><baseName><simpleValue>FireRating</simpleValue></baseName><value><xs:restriction><xs:pattern value="REI\d+"/></xs:restriction></value></property></requirements></specification>
<specification name="Slabs have a tag" ifcVersion="IFC4" identifier="TAG"><applicability><entity><name><simpleValue>IFCSLAB</simpleValue></name></entity></applicability>
<requirements><attribute><name><simpleValue>Tag</simpleValue></name></attribute></requirements></specification>
</specifications></ids>"#,
    )
    .unwrap();
    let o = run(&["-f", "json", "validate", &f, "--rules", ids.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(1));
    let v = json(&o);
    assert_eq!(v["name"], "T");
    let by_id = |id: &str| v["rules"].as_array().unwrap().iter().find(|r| r["id"] == id).cloned().unwrap_or_else(|| panic!("no rule {id}"));
    assert_eq!(by_id("FR")["status"], "passed");
    // minOccurs is 1 when the IDS leaves it out: some wall must be there
    assert_eq!(by_id("FR-applies")["status"], "passed");
    assert_eq!(by_id("TAG")["failed"].as_u64(), Some(1));
}

#[test]
fn validate_says_what_does_nothing() {
    let f = data("wall_opening.ifc");
    let said = |args: &[&str]| {
        let o = run(&[&["validate", &f], args].concat());
        (o.status.code().unwrap(), stdout(&o), String::from_utf8_lossy(&o.stderr).into_owned())
    };
    // no rule left: not a file without mistakes
    for source in [&["--quality"][..], &["--schema"], &["--rule", "IfcWall: true"]] {
        let (code, _, e) = said(&[source, &["--only", "quality.volumes"]].concat());
        assert!(code == 2 && e.contains("--only: no rule has the id \"quality.volumes\"."), "{source:?}: {e}");
    }
    let (code, out, e) = said(&["--quality", "--schema", "--only", "quality.far,quality.volum,schema.unique"]);
    assert!(code == 0 && e.contains("warning: --only: no rule has the id \"quality.volum\". Did you mean quality.volume?") && out.contains("schema.unique"), "{e}{out}");
    assert_eq!(said(&["--rule", ""]).0, 2);
    // options of another kind of check
    let (code, _, e) = said(&["-t", "IfcWall", "--only", "x", "--severity", "error"]);
    assert_eq!((code, e.matches("was ignored: it goes with").count()), (0, 3), "{e}");
    assert_eq!(said(&["--max", "5"]).2, "");
    // a formula that starts with a minus
    assert_eq!(said(&["--eval", "-7 % 3", "-t", "IfcWall"]).0, 0);
    assert_eq!(said(&["--rule", "-1 < 0"]).0, 0);
    assert!(run(&["validate", "--check", "-[A.B]"]).status.success());
    // nothing found
    let (code, out, e) = said(&["--eval", "[Name]", "-t", "IfcWal"]);
    assert!(code == 1 && out.contains("no element matches") && e.contains("Did you mean IFCWALL?"), "{e}");
    let o = run(&["-f", "csv", "validate", &data("broken.ifc")]);
    assert!(stdout(&o).starts_with("problem\n") && stdout(&o).lines().count() == 4 && !stdout(&o).contains('{'), "{}", stdout(&o));
}

#[test]
fn validate_eval_and_check() {
    let f = data("wall_opening.ifc");
    let o = run(&["validate", &f, "--eval", "len([Name]) * 2", "-t", "IfcWall"]);
    assert_eq!(stdout(&o).trim(), "#100 IFCWALL \"Wall 'A'\": 16");
    let o = run(&["-f", "json", "validate", &f, "--eval", "count(elements('IfcWall'))"]);
    assert_eq!(json(&o)["values"][0]["value"], 1);
    let o = run(&["-f", "csv", "validate", &f, "--eval", "'-1' & [Name]", "-t", "IfcWall"]);
    assert!(stdout(&o).contains(",\"'-1Wall ''A''\"
") || stdout(&o).contains(",'-1Wall 'A',"), "{}", stdout(&o));
    let o = run(&["validate", "--check", "[Pset_WallCommon.FireRating] != ''"]);
    assert!(o.status.success());
    assert_eq!(stdout(&o).trim(), "ok; reads [Pset_WallCommon.FireRating]");
    let o = run(&["-f", "json", "validate", "--check", "1 +"]);
    assert_eq!(o.status.code(), Some(1));
    assert_eq!(json(&o)["ok"], false);
}

#[test]
fn query() {
    let o = run(&["query", &data("wall_opening.ifc"), "#114", "IfcSlab"]);
    assert!(o.status.success());
    assert_eq!(stdout(&o), "#114=IFCCOLOURRGB($,1.,0.,0.);\n#300=IFCSLAB('0dS3BCk291UvhgP2a6eflL',$,'Slab',$,$,#301,#310,$,.FLOOR.);\n");
    let j = run(&["query", &data("wall_opening.ifc"), "--json", "401"]);
    assert_eq!(stdout(&j).trim(), r#"{"id":401,"type":"IFCPROPERTYSINGLEVALUE","args":["IsExternal",null,true,null]}"#);
    assert_eq!(run(&["query", &data("wall_opening.ifc"), "#999"]).status.code(), Some(1));
}

#[test]
fn tree_and_props() {
    let t = stdout(&run(&["tree", &data("wall_opening.ifc")]));
    assert!(t.starts_with("IFCPROJECT #1 \"Demo École\"\n  IFCSITE #30"), "{t}");
    assert!(t.contains("        IFCWALL #100 \"Wall 'A'\""));
    let p = stdout(&run(&["props", &data("wall_opening.ifc"), "--id", "100"]));
    assert!(p.contains(r#""FireRating":"REI60""#), "{p}");
}

#[test]
fn convert_to_standard_output() {
    let f = data("wall_opening.ifc");
    let o = run(&["convert", &f, "-", "--to", "csv", "-s", "id,name", "-t", "IfcWall"]);
    assert_eq!((o.status.code(), stdout(&o).replace("\r\n", "\n").as_str()), (Some(0), "id,name\n100,Wall 'A'\n"));
    assert!(String::from_utf8_lossy(&o.stderr).contains("standard output"));
    for bad in [vec!["convert", &f, "-"], vec!["convert", &f, "-", "--to", "obj"], vec!["-f", "json", "convert", &f, "-", "--to", "csv"]] {
        let o = run(&bad);
        assert!(o.status.code() == Some(2) && o.stdout.is_empty(), "{bad:?}");
    }
    assert!(!std::path::Path::new("-").exists());
}

#[test]
fn convert_names_the_flags_without_effect() {
    let f = data("wall_opening.ifc");
    let err = |args: &[&str]| String::from_utf8_lossy(&run(&[&["convert", &f], args].concat()).stderr).into_owned();
    let book = tmp("flags.xlsx");
    let said = err(&[book.to_str().unwrap(), "--for-excel", "--z-up"]);
    assert!(said.contains("--for-excel has no effect on xlsx: it is for csv and tsv") && said.contains("--z-up has no effect"), "{said}");
    let said = err(&[tmp("flags.stl").to_str().unwrap(), "--exclude", ""]);
    assert!(!said.contains("warning:"), "{said}");
}

#[test]
fn convert_all_formats() {
    for ext in ["glb", "obj", "stl"] {
        let out = tmp(&format!("wall.{ext}"));
        let o = run(&["convert", &data("wall_opening.ifc"), out.to_str().unwrap(), "--center"]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(err.contains("2 products") && err.contains("0 failed"), "{err}");
        assert!(std::fs::metadata(&out).unwrap().len() > 100);
    }
    assert!(tmp("wall.mtl").exists());
    let o = run(&["-j", "2", "convert", &data("geometry.ifc"), tmp("g.glb").to_str().unwrap(), "--exclude", "IfcColumn", "--segments", "12"]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("18 products") && err.contains("0 failed"), "{err}");
    // unsupported format
    assert_eq!(run(&["convert", &data("geometry.ifc"), "x.dae"]).status.code(), Some(2));
    // missing file
    assert_eq!(run(&["info", "does-not-exist.ifc"]).status.code(), Some(2));
    // ... also when its name contains "pipe" (it used to pass for a closed stdout)
    assert_eq!(run(&["info", "no-pipeline.ifc"]).status.code(), Some(2));
}

fn json(o: &Output) -> serde_json::Value {
    serde_json::from_str(&stdout(o)).unwrap_or_else(|e| panic!("{e}: {}", stdout(o)))
}

#[test]
fn elements_for_agents() {
    let f = data("wall_opening.ifc");
    // full records as NDJSON
    let o = run(&["-f", "ndjson", "elements", &f, "--type", "IfcWall"]);
    assert!(o.status.success());
    let rec: serde_json::Value = serde_json::from_str(stdout(&o).lines().next().unwrap()).unwrap();
    assert_eq!(rec["id"], 100);
    assert_eq!(rec["name"], "Wall 'A'");
    assert_eq!(rec["storey"], "Level 1");
    assert_eq!(rec["props"]["Pset_WallCommon"]["FireRating"], "REI60");
    // filter + select as a JSON array
    let o = run(&["-f", "json", "elements", &f, "-w", "Pset_WallCommon.IsExternal=true", "-s", "id,name,Pset_WallCommon.FireRating"]);
    assert_eq!(json(&o), serde_json::json!([{"id": 100, "name": "Wall 'A'", "Pset_WallCommon.FireRating": "REI60"}]));
    // CSV
    let o = run(&["-f", "csv", "elements", &f, "--type", "IfcWall,IfcSlab", "-s", "id,type,storey"]);
    assert_eq!(stdout(&o), "id,type,storey\n100,IFCWALL,Level 1\n300,IFCSLAB,Level 1\n");
    // grouping and counting
    // grouping: rows of the `group` operation, printed as flat records
    let o = run(&["-f", "json", "elements", &f, "--type", "IfcWall,IfcSlab,IfcOpeningElement", "-g", "storey,type"]);
    let g = json(&o);
    assert_eq!(g.as_array().unwrap().len(), 3, "{g}");
    assert!(g.as_array().unwrap().contains(&serde_json::json!({"storey": "Level 1", "type": "IFCWALL", "count": 1})), "{g}");
    let o = run(&["-f", "ndjson", "elements", &f, "--type", "IfcWall,IfcSlab", "-g", "storey"]);
    assert_eq!(stdout(&o), "{\"count\":2,\"storey\":\"Level 1\"}\n");
    let o = run(&["-f", "csv", "elements", &f, "--type", "IfcWall,IfcSlab", "-g", "storey"]);
    assert_eq!(stdout(&o), "storey,count\nLevel 1,2\n");
    let o = run(&["-f", "json", "elements", &f, "--count", "-w", "name~wall"]);
    assert_eq!(json(&o), serde_json::json!({"count": 1}));
    // no match -> exit 1, bad filter -> exit 2 with a JSON error on stderr
    assert_eq!(run(&["elements", &f, "-w", "name=nothing"]).status.code(), Some(1));
    let bad = run(&["-f", "json", "elements", &f, "-w", "oops"]);
    assert_eq!(bad.status.code(), Some(2));
    let e: serde_json::Value = serde_json::from_str(String::from_utf8_lossy(&bad.stderr).trim()).unwrap();
    assert_eq!(e["error"]["code"], "bad_input");
}

#[test]
fn machine_formats_and_describe() {
    let f = data("wall_opening.ifc");
    let i = json(&run(&["-f", "json", "info", &f, "--top", "0"]));
    assert_eq!(i["schema"], "IFC4", "the ABI shape: one schema name");
    assert_eq!(i["schemas"][0], "IFC4");
    assert_eq!(i["units"]["length_m"], 0.001);
    assert!(i["types"]["IFCWALL"].as_u64() == Some(1));
    let v = json(&run(&["-f", "json", "validate", &data("broken.ifc")]));
    assert_eq!(v["valid"], false);
    assert_eq!(v["problem_count"], 3);
    let t = json(&run(&["-f", "json", "tree", &f]));
    assert_eq!(t[0]["type"], "IFCPROJECT");
    let q = run(&["-f", "ndjson", "query", &f, "IfcProperty*"]);
    assert_eq!(stdout(&q).lines().count(), 3);
    let d = json(&run(&["describe"]));
    let names: Vec<&str> = d["commands"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
    for c in ["info", "validate", "index", "query", "elements", "fields", "tree", "props", "convert", "describe", "doctor"] {
        assert!(names.contains(&c), "{c} missing from describe");
    }
    let globals: Vec<&str> = d["global_args"].as_array().unwrap().iter().map(|a| a["long"].as_str().unwrap_or_default()).collect();
    for g in ["verbose", "log-level", "log-file"] {
        assert!(globals.contains(&g), "--{g} missing from describe: {globals:?}");
    }
    let doctor = d["commands"].as_array().unwrap().iter().find(|c| c["name"] == "doctor").unwrap();
    let args: Vec<&str> = doctor["args"].as_array().unwrap().iter().map(|a| a["name"].as_str().unwrap()).collect();
    assert_eq!(args, ["file", "geometry", "json", "cache", "clean", "clean_all", "dry_run"]);
    assert!(d["record_fields"].as_array().unwrap().iter().any(|x| x == "storey"));
    // missing file is a JSON io error
    let o = run(&["-f", "json", "info", "does-not-exist.ifc"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("\"code\":\"io\""), "{}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn saved_index_is_used() {
    let src = tmp("indexed.ifc");
    std::fs::copy(data("wall_opening.ifc"), &src).unwrap();
    let o = run(&["-f", "json", "index", src.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let j = json(&o);
    assert!(j["index_bytes"].as_u64().unwrap() > 0);
    let i = json(&run(&["-f", "json", "info", src.to_str().unwrap()]));
    assert_eq!(i["index"]["saved"], true);
    let direct = stdout(&run(&["-f", "ndjson", "elements", src.to_str().unwrap()]));
    let rescanned = stdout(&run(&["--no-index", "-f", "ndjson", "elements", src.to_str().unwrap()]));
    assert_eq!(direct, rescanned);
}

/// A valid model of a little over `mb` MB.
fn large_model(path: &std::path::Path, mb: usize) {
    let src = std::fs::read_to_string(data("wall_opening.ifc")).unwrap();
    let (head, tail) = src.split_at(src.rfind("ENDSEC;").unwrap());
    let mut body = String::from(head);
    for id in 100_000.. {
        if body.len() > mb << 20 {
            break;
        }
        body += &format!("#{id}=IFCCARTESIANPOINT(({id}.,0.,0.));\n");
    }
    std::fs::write(path, body + tail).unwrap();
    // the index of a file written this very moment is not relied on
    std::thread::sleep(std::time::Duration::from_millis(50));
}

#[test]
fn a_large_file_is_indexed_once_and_the_cache_cleaned() {
    let dir = tmp("cache_dir");
    let model = tmp("cached.ifc");
    large_model(&model, 9);
    let file = model.to_str().unwrap();
    let cached = |args: &[&str]| common::ifcnext().env("IFCNEXT_CACHE_DIR", &dir).args(args).output().unwrap();
    let doctor = |args: &[&str]| json(&cached(&[&["-f", "json", "doctor"], args].concat()));
    assert_eq!(doctor(&["--cache"])["cache"]["bytes"], 0);
    // small files are not worth an entry
    cached(&["info", &data("wall_opening.ifc")]);
    assert_eq!(doctor(&["--cache"])["cache"]["indexes"]["files"], 0);
    // the first command saves the index, the next one uses it: same answer
    let first = stdout(&cached(&["-f", "ndjson", "elements", file]));
    let c = doctor(&["--cache"]);
    assert_eq!((c["cache"]["indexes"]["files"].as_u64(), c["entries"][0]["state"].as_str()), (Some(1), Some("good")), "{c}");
    assert!(c["entries"][0]["file"].as_str().unwrap().ends_with("cached.ifc"));
    assert!(!model.with_extension("ifc.ifcx").exists(), "nothing next to the file");
    let again = cached(&["-v", "-f", "ndjson", "elements", file]);
    assert!(String::from_utf8_lossy(&again.stderr).contains("saved index"), "{}", String::from_utf8_lossy(&again.stderr));
    assert_eq!(stdout(&again), first);
    assert_eq!(stdout(&cached(&["--no-index", "-f", "ndjson", "elements", file])), first);
    // turned off: neither read nor written
    let off = common::ifcnext().env("IFCNEXT_CACHE_DIR", tmp("cache_off")).env("IFCNEXT_INDEX", "off").args(["info", file]).output().unwrap();
    assert!(off.status.success() && !tmp("cache_off").exists());
    // the file changes: the entry is out of date until the file is opened again
    large_model(&model, 10);
    let dry = doctor(&["--clean", "--dry-run"]);
    assert_eq!((dry["cleaned"]["removed"].as_u64(), dry["cache"]["unusable"]["files"].as_u64()), (Some(1), Some(1)), "{dry}");
    cached(&["info", file]);
    assert_eq!(doctor(&["--clean"])["cleaned"]["removed"], 0);
    // damaged behind the header: found by a cleaning
    let entry = std::fs::read_dir(dir.join("index")).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "idx")).unwrap();
    let mut b = std::fs::read(&entry).unwrap();
    let half = b.len() / 2;
    b[half] ^= 1;
    std::fs::write(&entry, b).unwrap();
    assert_eq!(doctor(&["--clean"])["cleaned"]["files"][0]["state"], "damaged");
    // a limit too small for it: not saved, and all goes by hand
    let small = common::ifcnext().env("IFCNEXT_CACHE_DIR", &dir).env("IFCNEXT_CACHE_MAX_MB", "1").args(["info", file]).output().unwrap();
    assert!(small.status.success() && !entry.exists());
    cached(&["info", file]);
    assert!(entry.exists());
    let done = stdout(&cached(&["doctor", "--clean-all"]));
    assert!(done.starts_with("removed 1 files") && !entry.exists(), "{done}");
    assert_eq!(cached(&["doctor", "--dry-run"]).status.code(), Some(2));
    assert!(stdout(&cached(&["doctor"])).contains("cache        0 B of at most"));
}

/// The first query does not wait for the table of the next ones, nor does
/// whoever reads its output.
#[test]
fn the_table_is_made_after_the_answer() {
    let (dir, model) = (tmp("table_cache"), tmp("table.ifc"));
    large_model(&model, 60);
    let body = std::fs::read_to_string(&model).unwrap();
    let walls: String = (0..300).map(|k| format!("#{}=IFCWALL('{k:022}',$,'New {}',$,$,$,$,$,$);\n", 90_000_000 + k, k % 3)).collect();
    std::fs::write(&model, body.replacen("DATA;\n", &format!("DATA;\n{walls}"), 1)).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(50));
    let file = model.to_str().unwrap();
    let ask = |args: &[&str]| common::ifcnext().env("IFCNEXT_CACHE_DIR", &dir).args(["-f", "json", "elements", file, "-w", "name=New 1", "--count"]).args(args).output().unwrap();
    let tables = || std::fs::read_dir(dir.join("index")).map_or(0, |d| d.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "tab")).count());
    // (three times: this test may itself be slower than the table)
    let mut first = ask(&[]);
    for _ in 0..2 {
        if tables() == 0 {
            break;
        }
        std::fs::remove_dir_all(&dir).unwrap();
        first = ask(&[]);
    }
    assert_eq!(json(&first)["count"], 100);
    assert_eq!(tables(), 0, "the pipes closed only when the table was there");
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while tables() == 0 {
        assert!(std::time::Instant::now() < end, "no table was made");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(stdout(&ask(&[])), stdout(&first));
    // `index` makes both before it ends
    let _ = std::fs::remove_dir_all(&dir);
    let index = common::ifcnext().env("IFCNEXT_CACHE_DIR", &dir).args(["-f", "json", "index", file]).output().unwrap();
    assert_eq!((&json(&index)["table"], tables()), (&true.into(), 1));
    assert_eq!(stdout(&ask(&[])), stdout(&first));
    // it is not a command for people
    assert!(!stdout(&common::ifcnext().arg("describe").output().unwrap()).contains("make-table"));
}

/// The line of every object is read once, and what cannot be read is told each time.
#[test]
fn a_line_that_cannot_be_read_is_told_from_what_was_saved() {
    let (dir, model) = (tmp("lines_cache"), tmp("lines.ifc"));
    large_model(&model, 9);
    let good = std::fs::read_to_string(&model).unwrap();
    let write = |text: &str| {
        std::fs::write(&model, text).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let ask = || {
        let o = common::ifcnext().env("IFCNEXT_CACHE_DIR", &dir).args(["elements", model.to_str().unwrap(), "-t", "IfcWall", "--limit", "1"]).output().unwrap();
        assert!(o.status.success());
        String::from_utf8(o.stderr).unwrap()
    };
    let saved = || std::fs::read_dir(dir.join("index")).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "lines"));
    write(&good.replacen("DATA;\n", "DATA;\n#99000000=IFCWALL('0000000000000000000001',$,,'W',$,$,$,$,$);\n", 1));
    let first = ask();
    assert!(first.contains("1 object has a line that cannot be read") && first.contains("#99000000 IFCWALL"), "{first}");
    let time = |p: &std::path::Path| std::fs::metadata(p).unwrap().modified().unwrap();
    let written = time(&saved().unwrap());
    assert_eq!(ask(), first);
    assert_eq!(time(&saved().unwrap()), written, "looked for again");
    // repaired: nothing to tell
    write(&good);
    assert!(!ask().contains("cannot be read"));
    assert!(!ask().contains("cannot be read"));
}

/// A file changed in any way under the same name is never answered from what
/// was saved of the one before.
#[test]
fn a_changed_file_is_never_read_as_the_old_one() {
    let (dir, folder) = (tmp("cache_changed"), tmp("models"));
    std::fs::create_dir_all(&folder).unwrap();
    let model = folder.join("m.ifc");
    let count = |name: &str| {
        let o = common::ifcnext().env("IFCNEXT_CACHE_DIR", &dir).args(["-f", "json", "elements", model.to_str().unwrap(), "-w", &format!("name={name}"), "--count"]).output().unwrap();
        json(&o)["count"].as_u64().unwrap()
    };
    large_model(&model, 9);
    let first = std::fs::read(&model).unwrap();
    let time = std::fs::metadata(&model).unwrap().modified().unwrap();
    let set_time = |p: &std::path::Path| std::fs::File::options().write(true).open(p).unwrap().set_modified(time).unwrap();
    // the wall's name, in the middle of the file where no sample is taken
    let body = String::from_utf8(first.clone()).unwrap();
    let wall = body.lines().find(|l| l.contains("=IFCWALL(")).unwrap().to_string();
    let named = |name: &str| -> Vec<u8> {
        let line = wall.replacen("'Wall 'A''", name, 1).replacen("'Wall ''A'''", name, 1);
        assert_ne!(line, wall, "{wall}");
        let without = body.replacen(&format!("{wall}\n"), "", 1);
        let middle = without.len() / 32 * 16 + without.len() / 64;
        let at = without[..middle].rfind('\n').unwrap() + 1;
        [&without.as_bytes()[..at], line.as_bytes(), b"\n", &without.as_bytes()[at..]].concat()
    };
    let (a, b, longer) = (named("'AAAA'"), named("'BBBB'"), named("'CCCCCCCC'"));
    assert_eq!(a.len(), b.len());
    let settle = || std::thread::sleep(std::time::Duration::from_millis(50));
    std::fs::write(&model, &a).unwrap();
    set_time(&model);
    settle();
    let check = |name: &str, what: &str| {
        for turn in ["first", "saved"] {
            for other in ["AAAA", "BBBB", "CCCCCCCC"] {
                assert_eq!(count(other), (other == name) as u64, "{what}, {turn} time: {other}");
            }
        }
    };
    check("AAAA", "a new file");
    // another size and time
    std::fs::write(&model, &longer).unwrap();
    settle();
    check("CCCCCCCC", "another size and time");
    std::fs::write(&model, &a).unwrap();
    set_time(&model);
    settle();
    check("AAAA", "the first contents again");
    // the same size and time, written in place
    std::fs::write(&model, &b).unwrap();
    set_time(&model);
    settle();
    check("BBBB", "same size, same time, in place");
    // the same size and time, another file moved over it, as programs save
    let new = folder.join("new.tmp");
    std::fs::write(&new, &a).unwrap();
    set_time(&new);
    settle();
    std::fs::rename(&new, &model).unwrap();
    check("AAAA", "same size, same time, replaced");
    // the same, its folder swapped with another
    let other = tmp("models_other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("m.ifc"), &b).unwrap();
    set_time(&other.join("m.ifc"));
    settle();
    std::fs::rename(&folder, tmp("models_old")).unwrap();
    std::fs::rename(&other, &folder).unwrap();
    check("BBBB", "same size, same time, another folder in its place");
    // written again and again without a pause: whatever is asked is of now
    for k in 0..12 {
        std::fs::write(&model, if k % 2 == 0 { &a } else { &b }).unwrap();
        set_time(&model);
        assert_eq!((count("AAAA"), count("BBBB")), if k % 2 == 0 { (1, 0) } else { (0, 1) }, "round {k}");
    }
}

#[test]
fn an_unknown_unit_prefix_is_said() {
    let text = std::fs::read_to_string(data("wall_opening.ifc")).unwrap();
    let f = tmp("mili.ifc");
    assert!(text.contains(".MILLI."));
    std::fs::write(&f, text.replace(".MILLI.", ".MILI.")).unwrap();
    let f = f.to_str().unwrap();
    for args in [vec!["info", f], vec!["convert", f, tmp("mili.glb").to_str().unwrap()]] {
        let o = run(&args);
        assert!(o.status.success() && String::from_utf8_lossy(&o.stderr).contains("the unit prefix .MILI. is unknown"), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
    }
    assert!(json(&run(&["-f", "json", "info", f]))["warnings"][0].as_str().unwrap().contains(".MILI."));
}

#[test]
fn glb_is_split_when_large() {
    let out = tmp("split.glb");
    let o = run(&["-f", "json", "convert", &data("geometry.ifc"), out.to_str().unwrap(), "--glb-split-mb", "0"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let j = json(&o);
    let files = j["files"].as_array().unwrap();
    assert!(files.len() > 1, "{j}");
    for f in files {
        let b = std::fs::read(f.as_str().unwrap()).unwrap();
        assert_eq!(&b[..4], b"glTF");
        assert_eq!(u32::from_le_bytes(b[8..12].try_into().unwrap()) as usize, b.len());
    }
}

#[test]
fn create_from_spec() {
    let spec = tmp("house.json");
    std::fs::write(
        &spec,
        r#"{"units": "mm", "project": "House", "ops": [
            {"op": "storey", "name": "L1", "elevation": 0},
            {"op": "wall", "start": [0, 0], "end": [5000, 0], "thickness": 200, "height": 3000,
             "openings": [{"offset": 1000, "width": 900, "height": 2100}]},
            {"op": "slab", "rect": [0, 0, 5000, 4000], "thickness": 200}
        ]}"#,
    )
    .unwrap();
    let out = tmp("house.ifc");
    let o = run(&["create", spec.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(stdout(&o).contains("3 elements, 1 openings"), "{}", stdout(&o));
    let v = run(&["validate", out.to_str().unwrap()]);
    assert!(v.status.success(), "{}", stdout(&v));
    let o = run(&["-f", "json", "elements", out.to_str().unwrap(), "-t", "IfcDoor", "--count"]);
    assert!(stdout(&o).contains('1'), "{}", stdout(&o));
    // an existing output is kept unless --overwrite
    let before = std::fs::read(&out).unwrap();
    let o = run(&["create", spec.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("exists"), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(std::fs::read(&out).unwrap(), before);
    let o = run(&["create", spec.to_str().unwrap(), "-o", out.to_str().unwrap(), "--overwrite"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    // errors name the operation and leave no file
    std::fs::write(&spec, r#"{"ops": [{"op": "slab", "thickness": 0.2}]}"#).unwrap();
    let bad = tmp("bad.ifc");
    let o = run(&["create", spec.to_str().unwrap(), "-o", bad.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("ops[0] (slab)"), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(!bad.exists());
}

/// The read commands run the shared operations: same data shapes as the ABI.
#[test]
fn read_commands_match_the_operations() {
    use ifcnext_ops::ops::model;
    let f = data("wall_opening.ifc");
    let m = ifcnext::Model::open(&f).unwrap();
    let cli = json(&run(&["--no-index", "-f", "json", "info", &f, "--top", "0"]));
    let op = model::info(&m, &serde_json::json!({})).unwrap();
    for (k, v) in op.as_object().unwrap() {
        assert_eq!(&cli[k], v, "info.{k}");
    }
    let req = serde_json::json!({"types": ["IfcWall", "IfcSlab"], "by": ["storey", "type"]});
    let cli = json(&run(&["-f", "json", "elements", &f, "-t", "IfcWall,IfcSlab", "-g", "storey,type"]));
    let rows: Vec<serde_json::Value> = model::group(&m, &req).unwrap()["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| serde_json::json!({"storey": r["keys"][0], "type": r["keys"][1], "count": r["count"]}))
        .collect();
    assert_eq!(cli, serde_json::Value::Array(rows));
    let cli = json(&run(&["-f", "json", "elements", &f, "-t", "IfcWall,IfcSlab", "--count"]));
    assert_eq!(cli, model::count(&m, &req).unwrap());
    // `query --json` records are those of the `get` operation
    let cli = stdout(&run(&["-f", "ndjson", "query", &f, "#100", "#401"]));
    let get: serde_json::Value = serde_json::from_str(&model::get(&m, &serde_json::json!({"ids": [100, 401]})).unwrap()).unwrap();
    let lines: Vec<serde_json::Value> = cli.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(serde_json::Value::Array(lines), get);
}

/// `ifcnext` with no logging asked for by the environment.
fn quiet() -> std::process::Command {
    let mut c = common::ifcnext();
    c.env_remove("IFCNEXT_LOG").env_remove("IFCNEXT_LOG_FILE");
    c
}

#[test]
fn logging_flags() {
    let f = data("wall_opening.ifc");
    // nothing printed by default
    let plain = quiet().args(["info", &f]).output().unwrap();
    assert!(plain.status.success() && plain.stderr.is_empty(), "{}", String::from_utf8_lossy(&plain.stderr));
    // -v: a line per model opened, on stderr; the output is the same (but for the time it took)
    let same = |o: &Output| stdout(o).lines().filter(|l| !l.starts_with("open time")).collect::<Vec<_>>().join("|");
    let v = quiet().args(["-v", "info", &f]).output().unwrap();
    assert_eq!(same(&v), same(&plain));
    let err = String::from_utf8_lossy(&v.stderr);
    assert!(err.contains(" INFO  ifcnext::model opened ") && err.contains("wall_opening.ifc") && err.contains("69 entities"), "{err}");
    assert!(!err.contains("DEBUG"), "{err}");
    // -vv (after the command too) and IFCNEXT_LOG: debug
    let vv = quiet().args(["convert", &f, tmp("log.obj").to_str().unwrap(), "-vv"]).output().unwrap();
    assert!(String::from_utf8_lossy(&vv.stderr).contains("DEBUG ifcnext::geom geometry kernel ready"), "{}", String::from_utf8_lossy(&vv.stderr));
    let env = quiet().env("IFCNEXT_LOG", "debug").args(["convert", &f, tmp("log2.obj").to_str().unwrap()]).output().unwrap();
    assert!(String::from_utf8_lossy(&env.stderr).contains("DEBUG ifcnext::geom"), "{}", String::from_utf8_lossy(&env.stderr));
    // --log-file: appended, nothing printed
    let log = tmp("ifcnext.log");
    let _ = std::fs::remove_file(&log);
    for _ in 0..2 {
        let o = quiet().args(["info", &f, "--log-file", log.to_str().unwrap()]).output().unwrap();
        assert!(o.status.success() && o.stderr.is_empty(), "{}", String::from_utf8_lossy(&o.stderr));
        assert_eq!(same(&o), same(&plain));
    }
    let text = std::fs::read_to_string(&log).unwrap();
    assert_eq!(text.lines().filter(|l| l.contains(" INFO  ifcnext::model opened ")).count(), 2, "{text}");
    // a file that cannot be written, or a level that does not exist: bad input
    let o = quiet().args(["info", &f, "--log-file", tmp("no-such-dir/x/y.log").to_str().unwrap()]).output().unwrap();
    assert_eq!(o.status.code(), Some(2), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(String::from_utf8_lossy(&o.stderr).contains("--log-file"));
    assert_eq!(quiet().args(["--log-level", "loud", "info", &f]).output().unwrap().status.code(), Some(2));
    let o = quiet().args(["--log-level", "INFO", "info", &f]).output().unwrap();
    assert!(String::from_utf8_lossy(&o.stderr).contains(" INFO  "), "{}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn doctor() {
    let text = quiet().arg("doctor").output().unwrap();
    assert!(text.status.success());
    let s = stdout(&text);
    assert!(s.starts_with("ifcnext doctor: attach this report to your bug report"), "{s}");
    for k in ["platform", "threads", "log ", "environment", "last error"] {
        assert!(s.contains(k), "{k} missing: {s}");
    }
    // a model: opened with debug records captured, and its geometry checked
    let o = quiet().args(["doctor", &data("wall_opening.ifc"), "--geometry", "--json"]).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let d = json(&o);
    for k in ["version", "abi", "host", "target", "build", "threads", "log", "env", "recent", "last_error"] {
        assert!(d.get(k).is_some(), "{k} missing: {d}");
    }
    assert_eq!(d["host"], "cli");
    let file = &d["file"];
    assert_eq!((file["ok"].as_bool(), file["entities"].as_u64(), file["schema"].as_str()), (Some(true), Some(69), Some("IFC4")), "{file}");
    assert!(file["geometry"]["products"].as_u64() > Some(0) && file["geometry"]["failed"] == 0, "{file}");
    let recs = file["records"].as_array().unwrap();
    assert!(recs.iter().any(|r| r["level"] == "debug" && r["op"] == "open"), "{file}");
    assert!(recs.iter().any(|r| r["level"] == "info" && r["message"].as_str().unwrap().starts_with("opened ")), "{file}");
    // a file that does not open: exit code 1, the error and what was logged
    let o = quiet().args(["-f", "json", "doctor", "no/such/model.ifc"]).output().unwrap();
    assert_eq!(o.status.code(), Some(1));
    let d = json(&o);
    assert_eq!(d["file"]["ok"], false);
    assert_eq!(d["file"]["error"]["code"], "io");
    assert!(d["file"]["records"].as_array().unwrap().iter().any(|r| r["level"] == "error" && r["op"] == "open"), "{d}");
    // text, with a broken file: its parse failure is reported, its contents are not
    let o = quiet().args(["doctor", &data("broken.ifc"), "--geometry"]).output().unwrap();
    let s = stdout(&o);
    assert!(s.contains("result       opened: IFC4"), "{s}");
}

/// The report lists environment variables by name, never their values.
#[test]
fn doctor_shows_no_secrets() {
    const SECRET: &str = "wJalrXUtnFEMI-K7MDENG-bPxRfiCYEXAMPLEKEY";
    const TOKEN: &str = "tok-3f9a7c1e-never-print";
    for args in [&["doctor", "--json"][..], &["doctor"][..], &["-vv", "doctor", "--json", "no/such/model.ifc"][..]] {
        let o = quiet().env("AWS_SECRET_ACCESS_KEY", SECRET).env("IFCNEXT_TOKEN", TOKEN).env("AZURE_STORAGE_KEY", "QUJDREVGR0g=").args(args).output().unwrap();
        let all = format!("{}{}", stdout(&o), String::from_utf8_lossy(&o.stderr));
        for s in [SECRET, TOKEN, "QUJDREVGR0g="] {
            assert!(!all.contains(s), "{s} leaked by {args:?}: {all}");
        }
        for k in ["AWS_SECRET_ACCESS_KEY", "IFCNEXT_TOKEN", "AZURE_STORAGE_KEY"] {
            assert!(all.contains(k), "{k} not listed by {args:?}: {all}");
        }
    }
}

#[test]
fn convert_to_data_formats() {
    let w = data("wall_opening.ifc");
    let err = |o: &Output| String::from_utf8_lossy(&o.stderr).into_owned();
    // every data format, the format from the extension
    for ext in ["csv", "tsv", "json", "ndjson", "xlsx", "sqlite", "parquet"] {
        let out = tmp(&format!("data.{ext}"));
        let o = run(&["convert", &w, out.to_str().unwrap()]);
        assert!(o.status.success(), "{ext}: {}", err(&o));
        assert!(err(&o).contains("elements: 7 rows"), "{ext}: {}", err(&o));
        assert!(std::fs::metadata(&out).unwrap().len() > 50, "{ext}");
    }
    assert!(std::fs::read(tmp("data.sqlite")).unwrap().starts_with(b"SQLite format 3\0"));
    assert!(std::fs::read(tmp("data.parquet")).unwrap().starts_with(b"PAR1"));
    assert!(std::fs::read(tmp("data.xlsx")).unwrap().starts_with(b"PK"));
    // --to, -t, -s; the output is replaced unless -n
    let out = tmp("walls.txt");
    let o = run(&["convert", &w, out.to_str().unwrap(), "--to", "csv", "-t", "IfcWall", "-s", "id,name,Pset_WallCommon.FireRating"]);
    assert!(o.status.success(), "{}", err(&o));
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "id,name,Pset_WallCommon.FireRating\r\n100,Wall 'A',REI60\r\n");
    assert!(run(&["convert", &w, out.to_str().unwrap(), "--to", "csv"]).status.success());
    let o = run(&["convert", &w, out.to_str().unwrap(), "--to", "csv", "-n"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(err(&o).contains("--no-clobber"), "{}", err(&o));
    // --tables, --narrow, -f json: the report
    let o = run(&["-f", "json", "convert", &w, tmp("t.sqlite").to_str().unwrap(), "--tables", "elements,tree", "--wide"]);
    assert!(o.status.success(), "{}", err(&o));
    let j = json(&o);
    assert_eq!(j["format"], "sqlite");
    assert_eq!(j["tables"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect::<Vec<_>>(), ["elements", "tree"]);
    assert!(j["tables"][0]["columns"].as_u64().unwrap() > 11, "wide: {j}");
    assert!(j["parse_seconds"].is_number());
    assert_eq!(run(&["convert", &w, tmp("x.csv").to_str().unwrap(), "--tables", "nope"]).status.code(), Some(2));
    assert_eq!(run(&["convert", &w, tmp("x.csv").to_str().unwrap(), "--tables", "elements,tree"]).status.code(), Some(2), "csv holds one table");
    // never over the input, never over an IFC file; ranges as in JSON
    let same = tmp("same.ifc");
    std::fs::copy(&w, &same).unwrap();
    let before = std::fs::read(&same).unwrap();
    for out in [same.clone(), tmp("other.ifc")] {
        let o = run(&["convert", same.to_str().unwrap(), out.to_str().unwrap(), "--to", "csv"]);
        assert_eq!(o.status.code(), Some(2), "{}", err(&o));
    }
    assert_eq!(std::fs::read(&same).unwrap(), before);
    assert!(!tmp("other.ifc").exists());
    assert_eq!(run(&["convert", &w, tmp("s.glb").to_str().unwrap(), "--segments", "2"]).status.code(), Some(2));
    assert_eq!(run(&["convert", &w, tmp("s.glb").to_str().unwrap(), "--glb-split-mb", "17592186044416"]).status.code(), Some(2));
    // XER: no tasks in this model, unless one activity per element
    let o = run(&["convert", &w, tmp("x.xer").to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(2));
    assert!(err(&o).contains("--activities elements"), "{}", err(&o));
    assert!(!tmp("x.xer").exists());
    assert!(run(&["convert", &w, tmp("x.xer").to_str().unwrap(), "--activities", "elements"]).status.success());
    assert!(std::fs::read_to_string(tmp("x.xer")).unwrap().starts_with("ERMHDR\t"));
    // --formats needs no files
    let o = run(&["convert", "--formats"]);
    assert!(o.status.success() && stdout(&o).contains("parquet"), "{}", err(&o));
    let o = run(&["-f", "json", "convert", "--formats"]);
    assert!(json(&o).as_array().unwrap().iter().any(|f| f["name"] == "usd"));
    // global flags after the subcommand work with --formats too
    let o = run(&["convert", "--formats", "-f", "json", "-j", "1"]);
    assert!(json(&o).as_array().unwrap().iter().any(|f| f["name"] == "xer"), "{}", err(&o));
    // a bad filter fails before the model is read
    assert_eq!(run(&["convert", "missing.ifc", tmp("x.csv").to_str().unwrap(), "-w", "name"]).status.code(), Some(2));
}

/// The first look fits a terminal: a line for each command and option, no more.
#[test]
fn the_first_help_is_short() {
    for args in [&[][..], &["-h"], &["--help"]] {
        let o = common::ifcnext().args(args).output().unwrap();
        let text = String::from_utf8([o.stdout, o.stderr].concat()).unwrap();
        assert!(text.contains("\n  info ") && text.contains("\nExamples:\n"), "{text}");
        assert!(text.lines().count() <= 44 && text.lines().all(|l| l.len() <= 80), "{args:?}:\n{text}");
    }
}

/// Mistakes that are often made get a tip; a name the model does not have is a warning in every format.
#[test]
fn common_mistakes_get_a_tip() {
    let file = data("wall_opening.ifc");
    let says = |args: &[&str]| {
        let o = common::ifcnext().args(args).output().unwrap();
        (o.status.code(), String::from_utf8_lossy(&o.stderr).into_owned())
    };
    for (args, tip) in [
        (&["elements", &file, "-t", "Wall"][..], "Did you mean IFCWALL"),
        (&["query", &file, "IfcWal"], "Did you mean IFCWALL"),
        (&["elements", &file, "-s", "nam"], "Did you mean name?"),
        (&["elements", &file, "-w", "FireRating=REI60"], "SET.NAME"),
        (&["elements", &file, "-w", "storey"], "-w \"storey=Level 1\""),
        (&[&file], "ifcnext info"),
    ] {
        let (_, text) = says(args);
        assert!(text.contains(tip), "{args:?}: {text}");
    }
    assert_eq!(says(&[&file]).0, Some(2));
    for args in [&["-f", "json", "elements", &file, "-t", "Wall"][..], &["-f", "json", "elements", &file, "-t", "Wall", "--count"], &["-f", "ndjson", "query", &file, "IfcWal"]] {
        let (code, text) = says(args);
        assert!(code == Some(1) && text.starts_with("warning: the model has no") && text.contains("Did you mean IFCWALL"), "{args:?}: {text}");
    }
    let (_, text) = says(&["-f", "csv", "elements", &file, "-t", "IfcWall", "-s", "name,Pset_WallCommon.IsExternl"]);
    assert!(text.contains("Did you mean Pset_WallCommon.IsExternal?"), "{text}");
    // a column that is empty for good reason gets none: only a name nothing has
    assert_eq!(says(&["elements", &file, "-t", "IfcWall", "-w", "name=nobody"]).1, "");
    assert_eq!(says(&["elements", &file, "-t", "ifcwall", "-s", "name,Pset_WallCommon.IsExternal,props"]).1, "");
}

/// A table is for people: asked for, or in a terminal. What programs read stays as it was.
#[test]
fn results_as_a_table() {
    let file = data("wall_opening.ifc");
    let run = |args: &[&str]| {
        let o = common::ifcnext().env("COLUMNS", "100").args(args).output().unwrap();
        (o.status.code(), stdout(&o))
    };
    let (code, t) = run(&["-f", "table", "elements", &file]);
    assert_eq!(code, Some(0));
    let lines: Vec<&str> = t.lines().collect();
    assert!(lines[1].starts_with("│ id") && lines[1].contains("│ storey"), "{t}");
    assert!(t.contains("Wall 'A'") && t.ends_with("\n7 rows\n"), "{t}");
    let (_, t) = run(&["-f", "table", "elements", &file, "-l", "2", "-s", "name,type"]);
    assert!(t.contains("2 of 7 rows. More: -l 100") && t.lines().count() == 7, "{t}");
    let (_, t) = run(&["-f", "table", "elements", &file, "-g", "storey"]);
    assert!(t.contains("│ (none)") && t.contains("│ Level 1") && t.contains("│ count"), "{t}");
    let (_, t) = run(&["-f", "table", "query", &file, "IfcWall", "#1"]);
    assert!(t.contains("│ IFCWALL") && t.contains("│ arguments") && t.ends_with("\n2 rows\n"), "{t}");
    assert_eq!(run(&["-f", "table", "elements", &file, "-t", "IfcRoof"]), (Some(1), "0 rows\n".into()));
    assert_eq!(run(&["-f", "table", "elements", &file, "--count"]).1, "7\n");
    let (_, t) = run(&["-f", "table", "fields", &file]);
    assert!(t.contains("│ field") && t.contains("│ Pset_WallCommon.IsExternal"), "{t}");
    assert_eq!(run(&["fields", &file, "--search", "isext"]), (Some(0), "Pset_WallCommon.IsExternal\t1\n".into()));
    assert_eq!(run(&["fields", &file, "--search", "nothing"]), (Some(1), String::new()));
    // read by a program, and not asked for: text, as before
    assert_eq!(run(&["elements", &file]), run(&["-f", "text", "elements", &file]));
    assert!(!run(&["elements", &file]).1.contains('│'));
    // a command without a table prints its text
    assert_eq!(run(&["-f", "table", "tree", &file]), run(&["tree", &file]));
}

/// Options that go together badly must not be dropped in silence.
#[test]
fn elements_options_are_used_or_refused() {
    let f = data("wall_opening.ifc");
    let count = run(&["elements", &f, "--count", "-l", "1"]);
    let all = stdout(&run(&["elements", &f, "--count"]));
    assert_ne!(all.trim(), "1");
    assert_eq!(stdout(&count), all, "the number of matches, whatever the limit");
    for other in [["-g", "type"], ["--sum", "id"]] {
        assert_eq!(run(&["elements", &f, "--count", other[0], other[1]]).status.code(), Some(2));
    }
    let sum = run(&["-f", "csv", "elements", &f, "-t", "IfcWall", "--sum", "Qto_WallBaseQuantities.Length"]);
    let text = stdout(&sum);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "count,sum(Qto_WallBaseQuantities.Length)");
    assert!(lines.len() == 2 && lines[1].starts_with("1,"), "{text}");
    let twice = run(&["-f", "ndjson", "elements", &f, "-t", "IfcWall", "-s", "name,name"]);
    assert_eq!(stdout(&twice).trim(), r#"{"name":"Wall 'A'"}"#);
}

#[test]
fn an_id_that_does_not_exist_is_named() {
    let o = run(&["query", &data("wall_opening.ifc"), "#1", "#99999"]);
    assert!(o.status.success() && stdout(&o).starts_with("#1=IFCPROJECT"));
    assert!(String::from_utf8_lossy(&o.stderr).contains("no entity #99999"));
}

#[test]
fn tree_and_info_as_csv() {
    let f = data("wall_opening.ifc");
    let tree = stdout(&run(&["-f", "csv", "tree", &f]));
    let lines: Vec<&str> = tree.lines().collect();
    assert_eq!(lines[0], "id,parent_id,depth,type,name,guid");
    assert!(lines[1].starts_with("1,,0,IFCPROJECT,"), "{tree}");
    assert!(lines[5].starts_with("100,50,4,IFCWALL,Wall 'A',"), "{tree}");
    let info = stdout(&run(&["-f", "csv", "info", &f]));
    assert!(info.starts_with("key,value\n"), "{info}");
    for row in ["schema,IFC4", "units.length_m,0.001", "types.IFCBUILDING,1", "header.author,Tester"] {
        assert!(info.lines().any(|l| l == row), "{row}: {info}");
    }
}
