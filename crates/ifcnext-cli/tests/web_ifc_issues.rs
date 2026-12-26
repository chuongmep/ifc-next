//! Cases from the web-ifc issue tracker (ThatOpen/engine_web-ifc) that need
//! more than geometry: text, numbers, headers, units, relations, edits and new
//! files. Geometry and colours are in `ifcnext-core/tests/web_ifc_issues.rs`,
//! which also explains the names and `#[ignore = "known bug: ..."]`.
//!
//! ```text
//! cargo test -p ifcnext-cli --test web_ifc_issues -- --ignored
//! ```
mod common;

use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

const HEAD: &str = "FILE_DESCRIPTION(('ViewDefinition [CoordinationView_V2.0]'),'2;1');
FILE_NAME('test','2023-08-04T14:40:03',('Me'),('Us'),'pre','app','nobody');
FILE_SCHEMA(('IFC4'));";

/// A project in metres and proxy #60, a cube of one metre.
const FRAME: &str = "#1=IFCPROJECT('0000000000000000000001',$,'P',$,$,$,$,(#2),#3);
#2=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-5,#4,$);
#3=IFCUNITASSIGNMENT((#5,#6));
#4=IFCAXIS2PLACEMENT3D(#7,$,$);
#5=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);
#6=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);
#7=IFCCARTESIANPOINT((0.,0.,0.));
#8=IFCLOCALPLACEMENT($,#4);
#13=IFCDIRECTION((0.,0.,1.));
#60=IFCBUILDINGELEMENTPROXY('0000000000000000000060',$,'W',$,$,#8,#61,$,$);
#61=IFCPRODUCTDEFINITIONSHAPE($,$,(#62));
#62=IFCSHAPEREPRESENTATION(#2,'Body','SweptSolid',(#70));
#70=IFCEXTRUDEDAREASOLID(#71,#4,#13,1.);
#71=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,1.,1.);
";

/// A file of its own in a folder that goes with it.
struct File(PathBuf);

impl File {
    fn new(text: &str) -> File {
        static FILES: AtomicUsize = AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("ifcnext_webifc_{}_{}", std::process::id(), FILES.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("m.ifc"), text).unwrap();
        File(d)
    }

    fn path(&self, name: &str) -> String {
        self.0.join(name).display().to_string()
    }

    /// Exit code, output and messages of `ifcnext COMMAND m.ifc MORE`.
    fn run(&self, command: &str, more: &[&str]) -> (i32, String, String) {
        let o = common::ifcnext().args(["--no-index", command]).arg(self.0.join("m.ifc")).args(more).output().unwrap();
        (o.status.code().unwrap_or(-1), String::from_utf8(o.stdout).unwrap(), String::from_utf8_lossy(&o.stderr).into_owned())
    }

    /// The output of a command that must succeed.
    fn out(&self, command: &str, more: &[&str]) -> String {
        let (code, out, err) = self.run(command, more);
        assert_eq!(code, 0, "{command} {more:?}: {err}");
        out
    }

    /// The attributes of entity `id`.
    fn args(&self, id: &str) -> Value {
        let mut v: Value = serde_json::from_str(&self.out("query", &[id, "-f", "json"])).unwrap();
        v[0]["args"].take()
    }

    /// The property sets of product #60.
    fn props(&self) -> Value {
        let mut v: Value = serde_json::from_str(&self.out("props", &["--id", "60"])).unwrap();
        v[0]["properties"].take()
    }

    /// The file after `ops`.
    fn edited(&self, ops: &Value) -> File {
        std::fs::write(self.0.join("ops.json"), ops.to_string()).unwrap();
        self.out("edit", &[&self.path("ops.json"), "-o", &self.path("new.ifc"), "--overwrite"]);
        File::new(&std::fs::read_to_string(self.0.join("new.ifc")).unwrap())
    }

    fn text(&self) -> String {
        std::fs::read_to_string(self.0.join("m.ifc")).unwrap()
    }
}

impl Drop for File {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The text of a file of `lines`, which replace those of `FRAME` with their numbers.
fn step(head: &str, lines: &str) -> String {
    let number = |l: &str| l.split('=').next().unwrap().to_string();
    let own: Vec<String> = lines.lines().map(number).collect();
    let frame: String = FRAME.lines().filter(|l| !own.contains(&number(l))).map(|l| format!("{l}\n")).collect();
    format!("ISO-10303-21;\nHEADER;\n{head}\nENDSEC;\nDATA;\n{frame}{lines}ENDSEC;\nEND-ISO-10303-21;\n")
}

fn ifc(schema: &str, lines: &str) -> File {
    File::new(&step(&HEAD.replace("IFC4", schema), lines))
}

/// Product #60 with a property set `PX` of `(name, value)`, as STEP text.
fn with(props: &[(&str, &str)]) -> File {
    let ids: Vec<String> = (0..props.len()).map(|i| format!("#{}", 90 + i)).collect();
    let mut lines = format!("#80=IFCRELDEFINESBYPROPERTIES('0000000000000000000080',$,$,$,(#60),#81);\n#81=IFCPROPERTYSET('0000000000000000000081',$,'PX',$,({}));\n", ids.join(","));
    for (id, (name, value)) in ids.iter().zip(props) {
        lines += &format!("{id}=IFCPROPERTYSINGLEVALUE('{name}',$,{value},$);\n");
    }
    ifc("IFC4", &lines)
}

/// What the label `step` reads as.
fn label(step: &str) -> String {
    with(&[("p", &format!("IFCLABEL('{step}')"))]).props()["PX"]["p"].as_str().unwrap().to_string()
}

fn set(name: &str, value: Value) -> Value {
    json!([{"op": "set_property", "element": 60, "pset": "PX", "name": name, "value": value}])
}

// -------------------------------------------------------------------- text

#[test]
fn issues_33_58_358_368_506_949_2146_text() {
    for (step, want) in [
        ("it''s", "it's"),
        (r"\X2\00E700E9\X0\t", "çét"),
        (r"V\X\E6gelement \X\E9", "Vægelement é"),
        (r"\X2\7d20586b571f\X0\", "素填土"),
        (r"\S\Drger", "Ärger"),
        (r"\X4\0001F600\X0\", "\u{1F600}"),
        (r"C:\\temp\\new", r"C:\temp\new"),
        (r"a\X\A0b", "a\u{a0}b"),
        ("æøå 素", "æøå 素"),
        ("a);#1=(b,c", "a);#1=(b,c"),
    ] {
        assert_eq!(label(step), want, "{step}");
    }
}

#[test]
fn issue_146_long_text() {
    let long: String = (0..2000).map(|i| format!("{i:05}|")).collect();
    assert_eq!(label(&long), long);
}

/// A text that is not encoded right does not spoil the next one.
#[test]
fn issues_986_1559_malformed_text() {
    for bad in [r"a\X\80b", r"\X\C3\X96sterreich", r"\X2\00", r"\X\", r"\S\", r"\Q\x"] {
        let f = with(&[("bad", &format!("IFCLABEL('{bad}')")), ("good", r"IFCLABEL('\X2\00D6\X0\sterreich')")]);
        assert_eq!(f.props()["PX"]["good"], "Österreich", "{bad}");
    }
}

/// Old programs on the Mac write their own encoding as Latin-1. In Latin-1
/// these codes are control characters, which no text has; but others mean
/// Windows-1252 with the same codes (issue 986 does, for the euro sign).
#[test]
#[ignore = "open question: the codes 80 to 9F are read as control characters, not as Mac OS Roman or Windows-1252"]
fn issue_468_mac_roman() {
    assert_eq!(label(r"C\X\99t\X\8E oppos\X\8E"), "Côté opposé");
}

/// What is written comes back, and every other line stays as it was.
#[test]
fn issues_273_406_440_494_636_2146_text_that_is_written() {
    let f = with(&[(r"Winkel_\X2\00B0\X0\''", "IFCPLANEANGLEMEASURE(130.)"), ("empty", "$")]);
    for text in ["bâtiment", "ât", "Don't", "'", r"C:\new\X2\", "Phäsen", "50 % °'", "\u{1F600} x", "a;b)/*", ""] {
        let after = f.edited(&set("new", json!(text)));
        assert_eq!(after.props()["PX"]["new"], text);
        for line in f.text().lines().filter(|l| !l.contains("IFCPROPERTYSET(")) {
            assert!(after.text().contains(line), "{line} was changed");
        }
    }
}

/// `\X2\` holds characters of 16 bits only: others need `\X4\`. IfcOpenShell
/// reads a name with a surrogate pair as an empty text.
#[test]
#[ignore = "known bug: characters above FFFF are written as surrogate pairs in \\X2\\, which other programs cannot read"]
fn issue_2146_emoji_that_is_written() {
    let after = with(&[("a", "$")]).edited(&set("new", json!("\u{1F600}"))).text();
    assert!(after.contains(r"IFCLABEL('\X4\0001F600\X0\')"), "{after}");
}

#[test]
fn issues_484_621_2244_empty_text_is_not_null() {
    let f = ifc("IFC4", "#18=IFCPOSTALADDRESS($,$,$,$,(''),$,'',$,'','Unknown');\n#90=IFCPROPERTYLISTVALUE('l',$,(IFCLABEL(''),IFCLABEL('x')),$);\n");
    assert_eq!(f.args("#18"), json!([null, null, null, null, [""], null, "", null, "", "Unknown"]));
    assert_eq!(f.args("#90")[2][0], json!(""));
}

// ----------------------------------------------------------------- numbers

#[test]
fn issues_292_454_463_658_1358_1464_1739_2148_numbers() {
    let p = with(&[
        ("a", "IFCLENGTHMEASURE(0.16)"),
        ("b", "IFCREAL(1.E-5)"),
        ("c", "IFCREAL(1.3E+14)"),
        ("d", "IFCREAL(-2.5e-07)"),
        ("e", "IFCINTEGER(-2147483649)"),
        ("f", "IFCINTEGER(9007199254740993)"),
        ("g", "IFCREAL(0)"),
    ])
    .out("props", &["--id", "60"]);
    for want in [r#""a":0.16,"#, r#""b":0.00001,"#, r#""c":130000000000000,"#, r#""d":-0.00000025,"#, r#""e":-2147483649,"#, r#""f":9007199254740993,"#, r#""g":0}"#] {
        assert!(p.contains(want), "no {want} in {p}");
    }
    let f = ifc("IFC4", "#90=IFCPROPERTYLISTVALUE('l',$,(IFCINTEGER(0),IFCREAL(0),IFCREAL(0.)),$);\n#91=IFCDIRECTION((1.E0,0,-5.E-1));\n");
    assert_eq!((f.args("#90")[2].clone(), f.args("#91")[0].clone()), (json!([0, 0, 0]), json!([1, 0, -0.5])));
}

/// A real number has a point, its exponent has none, a whole number neither.
#[test]
fn issues_214_229_387_422_534_650_695_numbers_that_are_written() {
    let f = with(&[("r", "IFCREAL(1.)"), ("i", "IFCINTEGER(1)"), ("w", "IFCWARPINGCONSTANTMEASURE(1.3E+14)")]);
    for (name, value, want) in [
        ("r", json!(0), "IFCREAL(0.)"),
        ("r", json!(0.16), "IFCREAL(0.16)"),
        ("r", json!(1e-7), "IFCREAL(1.E-7)"),
        ("r", json!(1.3e-7), "IFCREAL(1.3E-7)"),
        ("r", json!(1e300), "IFCREAL(1.E300)"),
        ("w", json!(1.3e14), "IFCWARPINGCONSTANTMEASURE(130000000000000.)"),
        ("i", json!(1_600_000_000), "IFCINTEGER(1600000000)"),
        ("i", json!(-3), "IFCINTEGER(-3)"),
        ("i", json!(2_147_483_648i64), "IFCINTEGER(2147483648)"),
    ] {
        let after = f.edited(&set(name, value)).text();
        assert!(after.contains(want), "no {want} in {after}");
    }
}

#[test]
fn issues_347_421_422_latitude_of_the_site() {
    let f = ifc("IFC2X3", "#200=IFCSITE('0000000000000000000200',$,'S',$,$,$,$,$,.ELEMENT.,(48,10,20,30),(-2,-40,-50,-60),0.,$,$);\n");
    let a = f.args("#200");
    assert_eq!((&a[9], &a[10]), (&json!([48, 10, 20, 30]), &json!([-2, -40, -50, -60])));
    let after = f.edited(&json!([{"op": "set_attribute", "id": 200, "attribute": "RefLatitude", "value": {"step": "(10,20,30)"}}, {"op": "set_attribute", "id": 200, "attribute": "RefElevation", "value": 12}]));
    assert!(after.text().contains(".ELEMENT.,(10,20,30),(-2,-40,-50,-60),12.,$,$);"), "{}", after.text());
}

#[test]
fn issues_436_498_528_740_1257_booleans() {
    let f = with(&[("t", "IFCBOOLEAN(.T.)"), ("f", "IFCBOOLEAN(.F.)"), ("u", "IFCLOGICAL(.U.)")]);
    assert_eq!(f.props()["PX"], json!({"t": true, "f": false, "u": "UNKNOWN"}));
    let after = f.edited(&set("t", json!(false))).text();
    assert!(after.contains("('t',$,IFCBOOLEAN(.F.),$)"), "{after}");
    let style = ifc("IFC2X3", "#90=IFCWINDOWSTYLE('0000000000000000000090',$,'x',$,$,$,$,'46',.NOTDEFINED.,.NOTDEFINED.,.F.,.T.);\n");
    let a = style.args("#90");
    assert_eq!((&a[8], &a[10], &a[11]), (&json!("NOTDEFINED"), &json!(false), &json!(true)));
}

/// Pixels are bits in quotes of their own kind: they stay in the file.
#[test]
fn issue_2152_binary_values() {
    let f = ifc("IFC4", "#90=IFCPIXELTEXTURE(.T.,.T.,$,$,$,1,1,3,(\"0FF00AA\"));\n");
    assert_eq!(f.args("#90")[8], json!(["0FF00AA"]));
    let after = f.edited(&set("new", json!(1))).text();
    assert!(after.contains("#90=IFCPIXELTEXTURE(.T.,.T.,$,$,$,1,1,3,(\"0FF00AA\"));"), "{after}");
}

// ------------------------------------------------------- header and layout

#[test]
fn issues_222_291_header() {
    let f = ifc("IFC2X3", "");
    let info = f.out("info", &[]);
    for want in ["ViewDefinition [CoordinationView_V2.0]", "2023-08-04T14:40:03", "Me", "Us", "app"] {
        assert!(info.contains(want), "no {want} in {info}");
    }
    let after = f.edited(&set("new", json!(1))).text();
    assert_eq!(after.split("DATA;").next(), f.text().split("DATA;").next(), "an edit keeps the header");
}

/// Previews, variants and other spellings of a schema open like the schema.
#[test]
fn issues_212_255_530_884_1171_1394_1762_1939_2162_2302_names_of_schemas() {
    for schema in ["IFC2X3", "IFC2X3TC1", "IFC2X_FINAL", "IFC2X2_FINAL", "IFC4", "ifc4", "IFC4X1", "IFC4X2", "IFC4X2SCGL", "IFC4X3", "IFC4x3", "IFC4X3_RC4", "IFC4X3_ADD1", "IFC4X3_ADD2"] {
        let f = ifc(schema, "");
        let info = f.out("info", &[]);
        assert!(info.lines().any(|l| l.starts_with("schema") && l.ends_with(schema)), "{info}");
        assert_eq!(f.out("elements", &["-t", "IfcBuildingElementProxy", "--count"]).trim(), "1", "{schema}");
        let after = f.edited(&json!([{"op": "set_attribute", "id": 60, "attribute": "Tag", "value": "T1"}])).text();
        assert!(after.contains("#8,#61,'T1',$);"), "{schema}: {after}");
    }
    // a class that only IFC2X3 has
    let f = ifc("IFC2X3", "#90=IFCELECTRICDISTRIBUTIONPOINT('0000000000000000000090',$,'E',$,$,#8,$,$,.SWITCHBOARD.,$);\n");
    assert_eq!(f.out("elements", &["-t", "IfcElectricDistributionPoint", "-s", "name"]).trim(), "E");
}

/// Comments, line breaks, spaces and small letters.
#[test]
fn issue_15_layout_of_the_file() {
    let text = step(HEAD, "").replace("#60=IFCBUILDINGELEMENTPROXY(", "/* a ; comment ' */ #60 =\r\n  IfcBuildingElementProxy (\n ").replace("DATA;", "/* x */ DATA;\n\n");
    let f = File::new(&text);
    assert_eq!(f.out("elements", &["-t", "IfcBuildingElementProxy", "-s", "name"]).trim(), "W");
}

/// A file that is cut off or no IFC ends with a message, and in time.
#[test]
fn issues_26_2150_files_that_are_not_right() {
    let good = step(HEAD, "");
    for (text, code, want) in [
        (good.replace("'W',$", "'W,$"), 2, "unterminated"),
        (good.replace("#5=", "/* no end #5="), 2, "unterminated comment"),
        (good.replace("HEADER;", "HAEDER;"), 2, "HEADER"),
        ("<!doctype html>".to_string(), 2, "not a STEP file"),
        (String::new(), 2, "not a STEP file"),
    ] {
        let (got, out, err) = File::new(&text).run("validate", &[]);
        assert!(got == code && format!("{out}{err}").contains(want), "{want}: {got} {out}{err}");
    }
}

/// A comment that never ends takes every line after it with it: an error that
/// names its line, as for a text or a statement without an end. After the data
/// it takes nothing.
#[test]
fn issue_2150_comment_without_an_end() {
    let (code, out, err) = File::new(&step(HEAD, "").replace("#60=", "/* no end #60=")).run("validate", &[]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(err.contains("unterminated comment at line "), "{out}{err}");
    let (code, out, err) = File::new(&format!("{}/* no end", step(HEAD, ""))).run("validate", &[]);
    assert_eq!(code, 0, "{out}{err}");
}

/// Units with a `*` or a dimension where the standard has the other.
#[test]
fn issues_522_2268_dimensions_of_units() {
    let f = ifc(
        "IFC4",
        "#5=IFCSIUNIT(#401,.LENGTHUNIT.,.MILLI.,.METRE.);
#6=IFCCONVERSIONBASEDUNIT(*,.PLANEANGLEUNIT.,'DEGREE',#402);
#401=IFCDIMENSIONALEXPONENTS(1,0,0,0,0,0,0);
#402=IFCMEASUREWITHUNIT(IFCPLANEANGLEMEASURE(0.0174532925199433),#403);
#403=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);
",
    );
    let info = f.out("info", &[]);
    assert!(info.contains("0.001 m") && info.contains("0.0174532925199433 rad"), "{info}");
}

// --------------------------------------------------- elements and relations

const RELATIONS: &str = "#60=IFCWALL('0000000000000000000060',$,'W',$,$,#8,#61,$,$);
#300=IFCWALLTYPE('0000000000000000000300',$,'T1',$,$,(#301),$,$,$,.NOTDEFINED.);
#301=IFCPROPERTYSET('0000000000000000000301',$,'PT',$,(#302));
#302=IFCPROPERTYSINGLEVALUE('fromType',$,IFCLENGTHMEASURE(2.),$);
#303=IFCRELDEFINESBYTYPE('0000000000000000000303',$,$,$,(#60),#300);
#304=IFCRELASSOCIATESMATERIAL('0000000000000000000304',$,$,$,(#60),#305);
#305=IFCMATERIALLAYERSETUSAGE(#306,.AXIS2.,.POSITIVE.,0.,$);
#306=IFCMATERIALLAYERSET((#307,#309),'Set',$);
#307=IFCMATERIALLAYER(#308,0.2,$,$,$,$,$);
#308=IFCMATERIAL('Concrete',$,$);
#309=IFCMATERIALLAYER(#310,0.1,$,$,$,$,$);
#310=IFCMATERIAL('Plaster',$,$);
#311=IFCRELASSOCIATESMATERIAL('0000000000000000000311',$,$,$,$,#308);
#312=IFCRELCONNECTSPATHELEMENTS('0000000000000000000312',$,$,$,$,#60,#60,$,$,.ATSTART.,.ATEND.);
#321=IFCBUILDING('0000000000000000000321',$,'hello',$,$,$,$,$,.ELEMENT.,$,$,$);
#322=IFCRELAGGREGATES('0000000000000000000322',$,$,$,#1,(#321));
#323=IFCRELCONTAINEDINSPATIALSTRUCTURE('0000000000000000000323',$,$,$,(#60,#325),#321);
#324=IFCFACILITYPART('0000000000000000000324',$,'deck',$,$,$,$,$,.ELEMENT.,.SUPERSTRUCTURE.,.LONGITUDINAL.);
#325=IFCALIGNMENT('0000000000000000000325',$,'A1',$,$,$,$,$);
#326=IFCRELAGGREGATES('0000000000000000000326',*,*,*,#321,(#324));
";

/// Properties and materials that come by the type or by layers, and relations
/// without members.
#[test]
fn issues_353_403_414_415_438_1873_types_and_materials() {
    let f = ifc("IFC4X3_ADD2", RELATIONS);
    assert_eq!(f.props(), json!({"PT": {"fromType": 2}}));
    assert_eq!(f.out("elements", &["-t", "IfcWall", "-s", "material,type_name"]).trim(), "Concrete / Plaster\tT1");
}

/// No site, a building without a placement, an alignment, a part of a bridge,
/// and a relation with `*` where `$` belongs.
#[test]
fn issues_117_444_478_776_1160_spatial_structure() {
    let tree = ifc("IFC4X3_ADD2", RELATIONS).out("tree", &[]);
    for want in ["IFCPROJECT #1", "  IFCBUILDING #321 \"hello\"", "    IFCWALL #60", "    IFCALIGNMENT #325", "    IFCFACILITYPART #324 \"deck\""] {
        assert!(tree.lines().any(|l| l.starts_with(want)), "no {want} in {tree}");
    }
    assert_eq!(ifc("IFC4X3_ADD2", RELATIONS).args("#324")[9], json!("SUPERSTRUCTURE"));
}

/// An element is found by its GlobalId, also when others have none.
#[test]
fn issues_285_351_381_393_find_by_global_id() {
    let f = ifc("IFC4", "#90=IFCWALL($,$,'none',$,$,$,$,$,$);\n#91=IFCWALL('1xS3BCk291UvhgP2a6eflK',$,'this',$,$,$,$,$,$);\n");
    assert_eq!(f.out("elements", &["-w", "guid=1xS3BCk291UvhgP2a6eflK", "-s", "id,name"]).trim(), "91\tthis");
}

/// A number that no entity has gives nothing, not the first entity.
#[test]
fn issues_224_entity_numbers() {
    let f = ifc("IFC4", "#4000000000=IFCMATERIAL('far',$,$);\n");
    let (code, out, _) = f.run("query", &["#9999"]);
    assert_eq!((code, out.as_str()), (1, ""));
    assert_eq!(f.args("#4000000000")[0], "far");
}

// ------------------------------------------------------- edits, new files

#[test]
fn issues_327_404_delete() {
    let f = ifc("IFC4X3_ADD2", RELATIONS);
    let after = f.edited(&json!([{"op": "delete_element", "ids": [60]}]));
    let text = after.text();
    assert!(!text.contains("#60=") && !text.contains("#60,") && !text.contains("#60)"), "{text}");
    assert_eq!(after.run("validate", &[]).0, 0, "no reference is left hanging");
}

/// A new line gets the next free number, and relations refer to it.
#[test]
fn issues_127_230_541_797_1227_1561_1581_new_lines() {
    let after = ifc("IFC4", "#900=IFCMATERIAL('last',$,$);\n").edited(&json!([{"op": "set_property", "element": 60, "pset": "PX", "properties": {"a": {"type": "IfcLengthMeasure", "value": 2}}}]));
    let text = after.text();
    let id = |class: &str| text.lines().find(|l| l.contains(class)).unwrap().split('=').next().unwrap().to_string();
    let (set, relation) = (id("IFCPROPERTYSET("), id("IFCRELDEFINESBYPROPERTIES("));
    assert!(set.len() == 4 && set.starts_with("#90") && relation != set, "{text}");
    assert!(text.lines().any(|l| l.starts_with(&relation) && l.ends_with(&format!(",$,$,$,(#60),{set});"))), "{text}");
    assert!(text.contains("('a',$,IFCLENGTHMEASURE(2.),$)"), "{text}");
}

/// A shape keeps its colour when something else is edited.
#[test]
fn issues_138_1502_styles_after_an_edit() {
    let f = ifc("IFC4", "#90=IFCSTYLEDITEM(#70,(#91),$);\n#91=IFCSURFACESTYLE('red',.BOTH.,(#92));\n#92=IFCSURFACESTYLESHADING(#93,$);\n#93=IFCCOLOURRGB($,1.,0.,0.);\n");
    let after = f.edited(&json!([{"op": "set_attribute", "id": 60, "attribute": "Name", "value": "new"}]));
    after.out("convert", &[&after.path("o.gltf")]);
    let gltf: Value = serde_json::from_str(&std::fs::read_to_string(after.path("o.gltf")).unwrap()).unwrap();
    assert_eq!(gltf["materials"][0]["pbrMetallicRoughness"]["baseColorFactor"], json!([1, 0, 0, 1]));
}

/// A new file passes the rules of its schema: numbers, lists of points,
/// derived attributes and GlobalIds are as the standard wants them.
#[test]
fn issues_214_503_572_683_863_893_905_994_1460_new_file() {
    for schema in ["IFC2X3", "IFC4", "IFC4X3"] {
        let f = File::new("");
        let furniture = if schema == "IFC2X3" { "IfcFurnishingElement" } else { "IfcFurniture" };
        let spec = json!({"schema": schema, "units": "mm", "project": "P", "ops": [
            {"op": "material", "name": "Béton", "color": [0.6, 0.6, 0.6]},
            {"op": "storey", "name": "Level 1", "elevation": 3000},
            {"op": "wall", "storey": "Level 1", "name": "Mur d'été", "start": [0, 0], "end": [4000, 0], "thickness": 200, "height": 3000, "material": "Béton",
             "psets": {"PX": {"a": 1.3e14, "b": 0.16, "c": true, "d": 5, "e": ""}}, "openings": [{"offset": 1000, "width": 900, "height": 2100, "fill": {"class": "IfcDoor", "name": "D"}}]},
            {"op": "element", "class": furniture, "name": "M", "storey": "Level 1", "mesh": {"positions": [0, 0, 0, 1000, 0, 0, 0, 1000, 0, 0, 0, 1000], "indices": [0, 2, 1, 0, 1, 3, 0, 3, 2, 1, 2, 3]}}
        ]});
        std::fs::write(f.path("spec.json"), spec.to_string()).unwrap();
        let o = common::ifcnext().arg("create").arg(f.path("spec.json")).args(["-o", &f.path("m.ifc"), "--overwrite"]).output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        f.out("validate", &["--schema"]);
        let text = f.text();
        assert!(text.contains("IFCGEOMETRICREPRESENTATIONSUBCONTEXT('Body','Model',*,*,*,*,"), "{text}");
        if schema != "IFC2X3" {
            assert!(text.contains("IFCCARTESIANPOINTLIST3D(((0.,0.,0.),("), "{text}");
        }
        let guids = f.out("elements", &["-s", "guid"]);
        for g in guids.lines() {
            assert!(g.len() == 22 && g.starts_with(['0', '1', '2', '3']) && g.chars().all(|c| c.is_ascii_alphanumeric() || "_$".contains(c)), "{g}");
        }
        let names = f.out("elements", &["-s", "name"]);
        assert!(names.lines().any(|l| l == "Mur d'été"), "{names}");
    }
}
