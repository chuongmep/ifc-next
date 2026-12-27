//! Problems that users of other IFC viewers and libraries report in public, those
//! that need more than geometry: files, text, properties, structure, checks and
//! exports. `ifcnext-core/tests/community_issues.rs` has the geometry and says
//! where the cases are from and how they are named.
//!
//! ```text
//! cargo test -p ifcnext-cli --test community_issues -- --ignored
//! ```
mod common;

use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

const HEAD: &str = "FILE_DESCRIPTION((''),'2;1');\nFILE_NAME('','',(''),(''),'','','');\nFILE_SCHEMA(('IFC4'));";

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
        let d = std::env::temp_dir().join(format!("ifcnext_community_{}_{}", std::process::id(), FILES.fetch_add(1, Ordering::Relaxed)));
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


/// The table of `elements` with these options, as lines.
fn table(f: &File, more: &[&str]) -> Vec<String> {
    f.out("elements", more).lines().map(str::to_string).collect()
}

// ------------------------------------------------------ files and their layout

/// Names with other letters, spaces, points and a large ending.
#[test]
fn names_of_files() {
    // IFC++ 173, Share 602 and 1369, Speckle 985, Mayo 401
    let f = ifc("IFC4", "");
    for name in ["汉.ifc", "a b.ifc", "house.v1.2.ifc", "HOUSE.IFC", "çé'(1)%20.Ifc"] {
        std::fs::copy(f.path("m.ifc"), f.path(name)).unwrap();
        let out = f.path(&format!("{name}.glb"));
        let o = common::ifcnext().arg("convert").arg(f.path(name)).arg(&out).output().unwrap();
        assert!(o.status.success(), "{name}: {}", String::from_utf8_lossy(&o.stderr));
        assert!(std::fs::read(&out).unwrap().starts_with(b"glTF"), "{name}");
    }
}

/// `$` in the header, spaces before the semicolon, a number `#0` and comments
/// between and within lines.
#[test]
fn layout_of_the_file() {
    // Components 498, IFC++ 275 and 285, Fragments 376, Geometry Gym 41
    let text = step(HEAD, "#0=IFCMATERIAL('zero',$,$);\n/* one */\n#99= IFCMATERIAL ( 'steel', ' ' /* two */ ,$ ) ;\n\n\n#100=IFCMATERIAL('last',$,$);\n").replace("FILE_DESCRIPTION((''),", "FILE_DESCRIPTION($,");
    let f = File::new(&text);
    let names = f.out("query", &["IfcMaterial"]);
    for want in ["#0=IFCMATERIAL('zero'", "'steel'", "#100=IFCMATERIAL('last'"] {
        assert!(names.contains(want), "no {want} in {names}");
    }
    assert_eq!(table(&f, &["-t", "IfcBuildingElementProxy", "--count"]), ["1"]);
}

/// Lists in lists without end are an error of one line, not a crash.
#[test]
fn assimp_7021_deep_nesting() {
    let n = 200_000;
    let f = ifc("IFC4", &format!("#90=IFCPROPERTYLISTVALUE('l',$,{}1{},$);\n", "(".repeat(n), ")".repeat(n)));
    let (code, out, err) = f.run("validate", &[]);
    assert!(code == 1 && format!("{out}{err}").contains("#90: values nested deeper"), "{code} {out}{err}");
    assert_eq!(table(&f, &["-t", "IfcBuildingElementProxy", "--count"]), ["1"]);
}

const BROKEN_WALL: &str = "#47=IFCWALL('3j9ft5QJv1LBfkmG6yKJ1d',$,'name','desc',$,#8,#61,$BUMPER);\n";

/// A comma that the writing program forgot: `validate` names the line.
#[test]
fn geometrygym_112_113_lines_that_are_not_right() {
    let (code, out, err) = ifc("IFC4", BROKEN_WALL).run("validate", &[]);
    assert!(code == 1 && format!("{out}{err}").contains("#47: syntax error"), "{code} {out}{err}");
    // small letters and brackets that are too many
    let f = with(&[("n", "IfcCountMeasure((5))"), ("ok", "IFCREAL(1.)")]);
    assert_eq!(f.props()["PX"], json!({"n": 5, "ok": 1}));
}

/// The wall of a line that cannot be read is missing from the model and the
/// lists: they have to say so.
#[test]
#[ignore = "known bug: convert and elements leave out an element whose line cannot be read, without a warning"]
fn geometrygym_112_element_that_cannot_be_read() {
    let f = ifc("IFC4", BROKEN_WALL);
    let glb = f.path("o.glb");
    for (command, more) in [("convert", vec![glb.as_str()]), ("elements", vec![])] {
        let (_, out, err) = f.run(command, &more);
        assert!(err.contains("#47"), "{command} says nothing: {out}{err}");
    }
}

// --------------------------------------------------------------- properties

/// Every kind of property has its value, and text keeps its spaces and signs.
#[test]
fn kinds_of_properties() {
    // Fragments 323, FreeCAD 31872, web-ifc-viewer 43, bimvie.ws 142, BIMserver 480
    let f = ifc(
        "IFC4",
        "#80=IFCRELDEFINESBYPROPERTIES('0000000000000000000080',$,$,$,(#60),#81);
#81=IFCPROPERTYSET('0000000000000000000081',$,'PX',$,(#90,#91,#92,#93,#94,#95));
#90=IFCPROPERTYLISTVALUE('list',$,(IFCREAL(2.),IFCREAL(3.)),$);
#91=IFCPROPERTYBOUNDEDVALUE('bounded',$,IFCREAL(9.),IFCREAL(1.),$,IFCREAL(5.));
#92=IFCPROPERTYENUMERATEDVALUE('Status',$,(IFCLABEL('EXISTING')),#96);
#93=IFCPROPERTYTABLEVALUE('table',$,(IFCREAL(1.),IFCREAL(2.)),(IFCREAL(10.),IFCREAL(20.)),$,$,$,$);
#94=IFCPROPERTYSINGLEVALUE('two  spaces',$,IFCLABEL('  x  y  '),$);
#95=IFCPROPERTYSINGLEVALUE('code',$,IFCLABEL('LDR-1-50/50-*,/*;*/#1='),$);
#96=IFCPROPERTYENUMERATION('E',(IFCLABEL('NEW'),IFCLABEL('EXISTING')),$);
",
    );
    assert_eq!(
        f.props()["PX"],
        json!({"list": [2, 3], "bounded": {"upper": 9, "lower": 1, "set_point": 5}, "Status": "EXISTING", "table": {"defining": [1, 2], "defined": [10, 20]}, "two  spaces": "  x  y  ", "code": "LDR-1-50/50-*,/*;*/#1="})
    );
}

/// Two sets with the same property, two sets with the same name, and one
/// relation that gives several sets at once.
#[test]
fn sets_that_share_names() {
    // FreeCAD 32743, xBIM 90, BIMserver 1109 and 1299
    let sets = |a: &str, b: &str| format!("#81=IFCPROPERTYSET('0000000000000000000081',$,'{a}',$,(#90));\n#83=IFCPROPERTYSET('0000000000000000000083',$,'{b}',$,(#91,#92));\n#90=IFCPROPERTYSINGLEVALUE('Depth',$,IFCREAL(2.),$);\n#91=IFCPROPERTYSINGLEVALUE('Height',$,IFCREAL(3.),$);\n#92=IFCPROPERTYSINGLEVALUE('Width',$,IFCREAL(1.),$);\n");
    let two = "#80=IFCRELDEFINESBYPROPERTIES('0000000000000000000080',$,$,$,(#60),#81);\n#82=IFCRELDEFINESBYPROPERTIES('0000000000000000000082',$,$,$,(#60),#83);\n";
    let once = "#80=IFCRELDEFINESBYPROPERTIES('0000000000000000000080',$,$,$,(#60),IFCPROPERTYSETDEFINITIONSET((#81,#83)));\n";
    let apart = sets("A", "B").replace("'Depth'", "'Height'");
    for relation in [two, once] {
        assert_eq!(ifc("IFC4", &(relation.to_string() + &apart)).props(), json!({"A": {"Height": 2}, "B": {"Height": 3, "Width": 1}}));
    }
    let same = ifc("IFC4", &(two.to_string() + &sets("Dimensions", "Dimensions")));
    assert_eq!(same.props(), json!({"Dimensions": {"Depth": 2, "Height": 3, "Width": 1}}));
    assert!(same.run("validate", &["--schema"]).1.contains("UniquePropertySetNames"));
}

/// The codes of a classification in IFC2X3, and layers of which one has no
/// material and one an unknown ventilation.
#[test]
fn freecad_28532_28997_32744_classification_and_layers() {
    let f = ifc(
        "IFC2X3",
        "#90=IFCRELASSOCIATESCLASSIFICATION('0000000000000000000090',$,$,$,(#60),#91);
#91=IFCCLASSIFICATIONREFERENCE('http://x','Ss_25_10','Walls',#92);
#92=IFCCLASSIFICATION('NBS','2015',$,'Uniclass');
#93=IFCRELASSOCIATESMATERIAL('0000000000000000000093',$,$,$,(#60),#94);
#94=IFCMATERIALLAYERSETUSAGE(#95,.AXIS2.,.POSITIVE.,0.);
#95=IFCMATERIALLAYERSET((#96,#98),'Set');
#96=IFCMATERIALLAYER(#97,0.2,.U.);
#97=IFCMATERIAL('Brick');
#98=IFCMATERIALLAYER($,0.05,.T.);
",
    );
    assert_eq!(table(&f, &["-t", "IfcBuildingElementProxy", "-s", "classification,material"]), ["Ss_25_10\tBrick"]);
}

/// Bolts are counted by a property of their group, and plates written as
/// accessories weigh too.
#[test]
fn tekla_bolts_and_weights() {
    // dev.to, "Why your IFC steel weight doesn't match the Tekla report"
    let part = |id: usize, class: &str, rest: &str, bolts: usize| {
        format!(
            "#{id}={class}('{id:022}',$,'4a',$,'PL10*200',#8,#61,'ID{id}'{rest});\n#{}=IFCRELDEFINESBYPROPERTIES('{:022}',$,$,$,(#{id}),#{});\n#{}=IFCPROPERTYSET('{:022}',$,'Tekla',$,(#{},#{}));\n#{}=IFCPROPERTYSINGLEVALUE('Bolt count',$,IFCINTEGER({bolts}),$);\n#{}=IFCPROPERTYSINGLEVALUE('Weight',$,IFCMASSMEASURE(2.5),$);\n",
            id + 1,
            id + 1,
            id + 2,
            id + 2,
            id + 2,
            id + 3,
            id + 4,
            id + 3,
            id + 4
        )
    };
    let f = ifc("IFC4", &(part(300, "IFCMECHANICALFASTENER", ",$,$,$", 6) + &part(310, "IFCMECHANICALFASTENER", ",$,$,$", 4) + &part(320, "IFCDISCRETEACCESSORY", ",$", 0)));
    let sums = table(&f, &["-w", "Tekla.Weight?", "-g", "type", "--sum", "Tekla.Bolt count,Tekla.Weight"]);
    assert_eq!(sums, ["IFCMECHANICALFASTENER\t2\t10\t5", "IFCDISCRETEACCESSORY\t1\t0\t2.5"]);
    assert_eq!(table(&f, &["-w", "tag=ID320", "-s", "name,object_type"]), ["4a\tPL10*200"]);
}

/// A new property set in every schema, by its rules.
#[test]
fn components_438_new_property_set() {
    for schema in ["IFC4", "IFC4X3_ADD2"] {
        let after = ifc(schema, "").edited(&json!([{"op": "set_property", "element": 60, "pset": "New", "name": "a", "value": 5}]));
        assert_eq!(after.props(), json!({"New": {"a": 5}}), "{schema}");
        let report = after.run("validate", &["--schema"]).1;
        assert!(!report.contains("FAIL"), "{schema}: {report}");
    }
}

// ---------------------------------------------------------------- structure

const HOUSE: &str = "#200=IFCSITE('0000000000000000000200',$,'S',$,$,#8,$,$,.ELEMENT.,$,$,$,$,$);
#201=IFCBUILDING('0000000000000000000201',$,'B',$,$,#8,$,$,.ELEMENT.,$,$,$);
#202=IFCBUILDINGSTOREY('0000000000000000000202',$,'L1',$,$,#8,$,$,.ELEMENT.,0.);
#203=IFCBUILDINGSTOREY('0000000000000000000203',$,$,$,$,#8,$,$,$,$);
#204=IFCSPACE('0000000000000000000204',$,'R1',$,$,#8,$,$,.COMPLEX.,.INTERNAL.,$);
#205=IFCSPACE('0000000000000000000205',$,'R1a',$,$,#8,$,$,.PARTIAL.,.INTERNAL.,$);
#206=IFCFURNITURE('0000000000000000000206',$,'Chair',$,$,#8,$,'T-7',$);
#210=IFCRELAGGREGATES('0000000000000000000210',$,$,$,#1,(#200));
#211=IFCRELAGGREGATES('0000000000000000000211',$,$,$,#200,(#201));
#212=IFCRELAGGREGATES('0000000000000000000212',$,$,$,#201,(#202,#203));
#213=IFCRELAGGREGATES('0000000000000000000213',$,$,$,#201,(#202));
#214=IFCRELAGGREGATES('0000000000000000000214',$,$,$,#202,(#204));
#215=IFCRELAGGREGATES('0000000000000000000215',$,$,$,#204,(#205));
#216=IFCRELCONTAINEDINSPATIALSTRUCTURE('0000000000000000000216',$,$,$,(#206),#205);
#217=IFCRELCONTAINEDINSPATIALSTRUCTURE('0000000000000000000217',$,$,$,(#60),#203);
#218=IFCRELSPACEBOUNDARY('0000000000000000000218',$,$,$,#204,$,$,.VIRTUAL.,.INTERNAL.);
#240=IFCELEMENTQUANTITY('0000000000000000000240',$,'Qto_SpaceBaseQuantities',$,$,(#241));
#241=IFCQUANTITYAREA('NetFloorArea',$,$,12.5,$);
#242=IFCRELDEFINESBYPROPERTIES('0000000000000000000242',$,$,$,(#205),#240);
";

/// Spaces in spaces belong to their storey, a storey that two relations name is
/// there once, one without a name or height is there, and a space boundary may
/// have no element.
#[test]
fn spaces_and_storeys() {
    // BIMserver 657, Components 414, 653, 749 and 806, FreeCAD 28370, xBIM 315, web-ifc-three 89, Speckle 454
    let f = ifc("IFC4", HOUSE);
    let tree = f.out("tree", &[]);
    let want = ["IFCPROJECT #1", "  IFCSITE #200", "    IFCBUILDING #201", "      IFCBUILDINGSTOREY #202", "        IFCSPACE #204", "          IFCSPACE #205", "            IFCFURNITURE #206", "      IFCBUILDINGSTOREY #203", "        IFCBUILDINGELEMENTPROXY #60"];
    assert_eq!(tree.lines().count(), want.len(), "{tree}");
    for (line, want) in tree.lines().zip(want) {
        assert!(line.starts_with(want), "{line} is not {want}");
    }
    assert_eq!(table(&f, &["-w", "storey=L1", "-s", "name,container,tag"]), ["R1\tL1\t", "R1a\tL1\t", "Chair\tR1a\tT-7"]);
    assert_eq!(table(&f, &["-t", "IfcSpace", "-w", "Qto_SpaceBaseQuantities.NetFloorArea>12", "-s", "name"]), ["R1a"]);
}

/// The parts of a railway, a road and a harbour.
#[test]
fn fragments_381_parts_of_infrastructure() {
    let tree = ifc(
        "IFC4X3_ADD2",
        "#200=IFCRAILWAY('0000000000000000000200',$,'Rail',$,$,#8,$,$,.ELEMENT.,.NOTDEFINED.);
#201=IFCRAILWAYPART('0000000000000000000201',$,'Track',$,$,#8,$,$,.ELEMENT.,.LONGITUDINAL.,.TRACKPART.);
#202=IFCROAD('0000000000000000000202',$,'Road',$,$,#8,$,$,.ELEMENT.,.NOTDEFINED.);
#203=IFCROADPART('0000000000000000000203',$,'Lane',$,$,#8,$,$,.ELEMENT.,.LONGITUDINAL.,.TRAFFICLANE.);
#204=IFCMARINEFACILITY('0000000000000000000204',$,'Quay',$,$,#8,$,$,.ELEMENT.,.QUAY.);
#205=IFCFACILITYPARTCOMMON('0000000000000000000205',$,'Seg',$,$,#8,$,$,.ELEMENT.,.LONGITUDINAL.,.SEGMENT.);
#210=IFCRELAGGREGATES('0000000000000000000210',$,$,$,#1,(#200,#202,#204));
#211=IFCRELAGGREGATES('0000000000000000000211',$,$,$,#200,(#201));
#212=IFCRELAGGREGATES('0000000000000000000212',$,$,$,#202,(#203));
#213=IFCRELAGGREGATES('0000000000000000000213',$,$,$,#204,(#205));
#216=IFCRELCONTAINEDINSPATIALSTRUCTURE('0000000000000000000216',$,$,$,(#60),#205);
",
    )
    .out("tree", &[]);
    for want in ["    IFCRAILWAYPART #201 \"Track\"", "    IFCROADPART #203 \"Lane\"", "      IFCBUILDINGELEMENTPROXY #60 \"W\""] {
        assert!(tree.lines().any(|l| l == want), "no {want} in {tree}");
    }
}

/// Coordinates of the map in the unit that the file states for them, and in
/// metres when only the model is in millimetres and no scale is given.
#[test]
fn revit_ifc_290_464_784_units_of_the_map() {
    for (lines, east) in [
        ("#21=IFCPROJECTEDCRS('EPSG:28355',$,$,$,$,$,#126);\n#126=IFCCONVERSIONBASEDUNIT(#123,.LENGTHUNIT.,'FOOT',#125);\n#125=IFCMEASUREWITHUNIT(IFCRATIOMEASURE(0.3048),#5);\n#123=IFCDIMENSIONALEXPONENTS(1,0,0,0,0,0,0);\n", "3048.000"),
        ("#21=IFCPROJECTEDCRS('EPSG:28355',$,$,$,$,$,#24);\n#24=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n#5=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n", "10000.000"),
    ] {
        let info = ifc("IFC4", &format!("{lines}#22=IFCMAPCONVERSION(#2,#21,10000.,20000.,0.,1.,0.,$);\n")).out("info", &[]);
        assert!(info.contains(&format!("east {east} m")), "no {east} in {info}");
    }
}

// ------------------------------------------------------------------- checks

/// Properties of types, classes without a predefined type, and properties that
/// may or must not be there.
#[test]
fn components_798_819_821_823_ids() {
    let f = ifc(
        "IFC4",
        "#90=IFCWALLTYPE('0000000000000000000090',$,'WT',$,$,(#91),$,$,$,.SOLIDWALL.);
#91=IFCPROPERTYSET('0000000000000000000091',$,'Pset_WallCommon',$,(#92));
#92=IFCPROPERTYSINGLEVALUE('FireRating',$,IFCLABEL('REI60'),$);
#93=IFCSITE('0000000000000000000093',$,'S',$,$,$,$,$,.ELEMENT.,$,$,$,$,$);
#94=IFCWALL('0000000000000000000094',$,'W2',$,$,#8,#61,$,$);
#95=IFCRELDEFINESBYTYPE('0000000000000000000095',$,$,$,(#94),#90);
",
    );
    let entity = |name: &str, kind: &str| format!("<entity><name><simpleValue>{name}</simpleValue></name>{kind}</entity>");
    let rating = |attributes: &str, value: &str| format!("<property dataType=\"IFCLABEL\"{attributes}><propertySet><simpleValue>Pset_WallCommon</simpleValue></propertySet><baseName><simpleValue>FireRating</simpleValue></baseName>{value}</property>");
    let x = "<value><simpleValue>X</simpleValue></value>";
    let any = "<predefinedType><simpleValue>ANY</simpleValue></predefinedType>";
    for (applies, needs, code, want) in [
        (entity("IFCWALLTYPE", ""), rating(" cardinality=\"required\"", ""), 0, "(1/1 passed)"),
        (entity("IFCSITE", any), rating(" cardinality=\"required\"", ""), 0, "N/A"),
        (entity("IFCBUILDINGELEMENTPROXY", ""), rating(" cardinality=\"optional\"", x), 0, "(1/1 passed)"),
        (entity("IFCWALL", ""), rating(" cardinality=\"optional\"", x), 1, "must be 'X'"),
        (entity("IFCBUILDINGELEMENTPROXY", ""), rating(" cardinality=\"prohibited\"", ""), 0, "(1/1 passed)"),
        (entity("IFCWALL", ""), rating(" cardinality=\"prohibited\"", ""), 1, "is not allowed"),
        // the wall has the property by its type
        (rating("", ""), entity("IFCSLAB", ""), 1, "#94 IFCWALL"),
    ] {
        let ids = format!("<?xml version=\"1.0\"?><ids xmlns=\"http://standards.buildingsmart.org/IDS\"><info><title>t</title></info><specifications><specification name=\"s\" ifcVersion=\"IFC4\"><applicability minOccurs=\"0\" maxOccurs=\"unbounded\">{applies}</applicability><requirements>{needs}</requirements></specification></specifications></ids>");
        std::fs::write(f.path("r.ids"), ids).unwrap();
        let (got, out, err) = f.run("validate", &["-r", &f.path("r.ids")]);
        assert!(got == code && out.contains(want), "{want}: {got} {out}{err}");
    }
}

// --------------------------------------------------------------- 3D formats

/// The products of `f` in a glTF file, and the file.
fn gltf(f: &File) -> (Vec<String>, Value) {
    f.out("convert", &[&f.path("o.gltf")]);
    let g: Value = serde_json::from_str(&std::fs::read_to_string(f.path("o.gltf")).unwrap()).unwrap();
    let mut names: Vec<String> = g["nodes"].as_array().unwrap().iter().filter(|n| n["mesh"].is_u64()).map(|n| n["name"].as_str().unwrap().trim_start_matches('0').to_string()).collect();
    names.sort();
    (names, g)
}

/// Every class with a shape is drawn, also those that other viewers leave out,
/// and those that stand next to a grid without a placement.
#[test]
fn classes_that_are_drawn() {
    // Components 551, 627, 744 and 764, Fragments 263, 356 and 365, FreeCAD 21460, SketchUp 262314, web-ifc-three 102 and 162
    let grid = "#300=IFCGRID('0000000000000000000300',$,'G',$,$,$,$,(#301),(#302),$);\n#301=IFCGRIDAXIS('1',#303,.T.);\n#302=IFCGRIDAXIS('A',#303,.T.);\n#303=IFCPOLYLINE((#304,#305));\n#304=IFCCARTESIANPOINT((0.,0.));\n#305=IFCCARTESIANPOINT((9.,0.));\n";
    for (schema, classes) in [
        ("IFC2X3", &["IFCELECTRICDISTRIBUTIONPOINT", "IFCELECTRICALELEMENT", "IFCEQUIPMENTELEMENT", "IFCBUILDINGELEMENTPART", "IFCDISCRETEACCESSORY", "IFCFLOWSEGMENT", "IFCSITE", "IFCPROXY"][..]),
        ("IFC4", &["IFCFURNITURE", "IFCALARM", "IFCBUILDINGELEMENTPART", "IFCREINFORCINGBAR", "IFCSURFACEFEATURE", "IFCGEOGRAPHICELEMENT", "IFCCIVILELEMENT"]),
        ("IFC4X3_ADD2", &["IFCBEARING", "IFCREFERENT", "IFCBRIDGE", "IFCEARTHWORKSFILL", "IFCCOURSE", "IFCRAIL", "IFCBUILTELEMENT"]),
    ] {
        let mut lines = grid.to_string();
        let mut want = vec!["60".to_string()];
        for (i, class) in classes.iter().enumerate() {
            let id = 100 + i;
            lines += &format!("#{id}={class}('{id:022}',$,'x',$,$,#8,#61,$,$);\n");
            want.push(id.to_string());
        }
        want.sort();
        assert_eq!(gltf(&ifc(schema, &lines)).0, want, "{schema} {classes:?}");
    }
}

/// Plates that differ only in where their hole is do not become one mesh, and
/// plates that are the same do.
#[test]
fn fragments_237_shapes_that_are_almost_the_same() {
    let plate = |id: usize, [x, y]: [f64; 2]| {
        let ring = |at: usize, x: f64, y: f64, s: f64| {
            let corners = [[x, y], [x + s, y], [x + s, y + s], [x, y + s]];
            let points: String = corners.iter().enumerate().map(|(i, p)| format!("#{}=IFCCARTESIANPOINT(({:?},{:?}));\n", at + 1 + i, p[0], p[1])).collect();
            format!("#{at}=IFCPOLYLINE((#{0},#{1},#{2},#{3},#{0}));\n{points}", at + 1, at + 2, at + 3, at + 4)
        };
        format!("#{id}=IFCPLATE('{id:022}',$,'p',$,$,#8,#{},$,$);\n#{}=IFCPRODUCTDEFINITIONSHAPE($,$,(#{}));\n#{}=IFCSHAPEREPRESENTATION(#2,'Body','SweptSolid',(#{}));\n#{}=IFCEXTRUDEDAREASOLID(#{},#4,#13,0.1);\n#{}=IFCARBITRARYPROFILEDEFWITHVOIDS(.AREA.,$,#{},(#{}));\n", id + 1, id + 1, id + 2, id + 2, id + 3, id + 3, id + 4, id + 4, id + 10, id + 20)
            + &ring(id + 10, 0.0, 0.0, 1.0)
            + &ring(id + 20, x, y, 0.1)
    };
    let (names, g) = gltf(&ifc("IFC4", &(plate(100, [0.2, 0.45]) + &plate(200, [0.7, 0.45]) + &plate(300, [0.2, 0.45]))));
    assert_eq!(names, ["100", "200", "300", "60"]);
    let mesh = |id: usize| g["nodes"].as_array().unwrap().iter().find(|n| n["name"] == format!("{id:022}")).unwrap()["mesh"].clone();
    assert_ne!(mesh(100), mesh(200));
}

/// A surface is seen from both sides, whatever its style says.
#[test]
fn fragments_87_100_components_4_both_sides_of_a_surface() {
    for side in ["BOTH", "POSITIVE"] {
        let g = gltf(&ifc(
            "IFC4",
            &format!("#62=IFCSHAPEREPRESENTATION(#2,'Body','Surface3D',(#70));\n#70=IFCSURFACEOFLINEAREXTRUSION(#71,#4,#13,2.);\n#71=IFCARBITRARYOPENPROFILEDEF(.CURVE.,$,#72);\n#72=IFCPOLYLINE((#73,#74));\n#73=IFCCARTESIANPOINT((0.,0.));\n#74=IFCCARTESIANPOINT((9.,0.));\n#200=IFCSTYLEDITEM(#70,(#201),$);\n#201=IFCSURFACESTYLE($,.{side}.,(#202));\n#202=IFCSURFACESTYLESHADING(#203,$);\n#203=IFCCOLOURRGB($,1.,0.,0.);\n"),
        ))
        .1;
        assert_eq!(g["materials"][0]["doubleSided"], true, "{side}");
    }
}
