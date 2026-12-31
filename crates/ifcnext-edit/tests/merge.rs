//! `merge`: several files in one.

use ifcnext::geom::{Kernel, Settings};
use ifcnext::georef::MapPosition;
use ifcnext::{Model, Value};
use ifcnext_edit::{merge, Editor, ErrorKind, MergeOptions, Merged};
use serde_json::{json, Value as Json};
use std::path::{Path, PathBuf};

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("ifcnext_merge_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }

    fn write(&self, name: &str, spec: Json) -> PathBuf {
        let p = self.0.join(name);
        ifcnext_write::json::build(std::fs::File::create(&p).unwrap(), &spec).unwrap();
        p
    }

    fn append(&self, file: &Path, data: &str) {
        let text = std::fs::read_to_string(file).unwrap();
        let (head, tail) = text.rsplit_once("ENDSEC;").unwrap();
        std::fs::write(file, format!("{head}{data}ENDSEC;{tail}")).unwrap();
    }

    fn merge(&self, files: &[&PathBuf], o: MergeOptions) -> (Model, Merged) {
        let out = self.0.join("out.ifc");
        let files: Vec<PathBuf> = files.iter().map(|p| p.to_path_buf()).collect();
        let r = merge(&files, Some(&out), &MergeOptions { overwrite: true, ..o }).unwrap();
        let m = Model::from_bytes(std::fs::read(&out).unwrap()).unwrap();
        assert_eq!((r.entities as usize, r.bytes), (m.len(), m.file_size() as u64));
        assert!(m.duplicates.is_empty());
        for e in m.iter() {
            ifcnext_edit::raw::each_reference(e.raw_args(), |id| assert!(m.contains(id), "#{} names #{id}, which is not there", e.id()));
        }
        (m, r)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A building with a storey at 3 m and one element on it, 6 m long and 3 m high.
fn building(schema: &str, units: &str, metre: f64, wall: &str) -> Json {
    json!({"schema": schema, "units": units, "project": "P", "site": "Site", "building": "House", "seed": wall, "timestamp": 0, "ops": [
        {"op": "storey", "name": "Level 1", "elevation": 3.0 * metre},
        {"op": "wall", "name": wall, "start": [0, 0], "end": [6.0 * metre, 0], "thickness": 0.2 * metre, "height": 3.0 * metre, "psets": {"Size": {"Gap": {"type": "IfcLengthMeasure", "value": 0.05 * metre}, "Text": "6.0 #1"}}},
    ]})
}

fn count(m: &Model, ty: &str) -> usize {
    m.by_type(ty).count()
}

fn named<'a>(m: &'a Model, name: &str) -> ifcnext::Entity<'a> {
    m.iter().find(|e| e.type_name().starts_with("IFCWALL") && e.args().unwrap()[2].as_str().as_deref() == Some(name)).unwrap()
}

/// Low and high corner of the shape of `id`, in metres.
fn corners(m: &Model, id: u64) -> [f64; 6] {
    let k = Kernel::new(m, Settings::default());
    let (lo, hi) = k.shape(id).unwrap().unwrap().world_mesh(k.length_unit).bbox().unwrap();
    [lo.x, lo.y, lo.z, hi.x, hi.y, hi.z]
}

fn near(a: [f64; 6], b: [f64; 6]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6)
}

#[test]
fn files_share_the_project_and_the_storeys_of_one_name() {
    let d = Dir::new("join");
    for schema in ["IFC2X3", "IFC4", "IFC4X3_ADD2"] {
        let a = d.write("a.ifc", building(schema, "mm", 1000.0, "A"));
        let b = d.write("b.ifc", building(schema, "mm", 1000.0, "B"));
        let (m, r) = d.merge(&[&a, &b], MergeOptions::default());
        for ty in ["IFCPROJECT", "IFCSITE", "IFCBUILDING", "IFCBUILDINGSTOREY", "IFCUNITASSIGNMENT", "IFCGEOMETRICREPRESENTATIONCONTEXT", "IFCAPPLICATION"] {
            assert_eq!(count(&m, ty), 1, "{schema} {ty}");
        }
        let joined: Vec<(&str, &str)> = r.models[1].joined.iter().map(|(t, n)| (t.as_str(), n.as_str())).collect();
        assert_eq!(joined, [("IFCSITE", "Site"), ("IFCBUILDING", "House"), ("IFCBUILDINGSTOREY", "Level 1")]);
        assert!(!r.models[1].converted && !r.models[1].moved && r.warnings.is_empty(), "{r:?}");
        // both walls are on the one storey
        let storey = m.by_type("IFCBUILDINGSTOREY").next().unwrap().id();
        let on_it: Vec<u64> = m.by_type("IFCRELCONTAINEDINSPATIALSTRUCTURE").filter(|r| r.args().unwrap()[5].as_ref() == Some(storey)).flat_map(|r| r.args().unwrap()[4].as_refs()).collect();
        assert!(on_it.contains(&named(&m, "A").id()) && on_it.contains(&named(&m, "B").id()), "{schema}");
        // each with a parent once
        assert_eq!(count(&m, "IFCRELAGGREGATES"), 3);
        assert!(near(corners(&m, named(&m, "A").id()), corners(&m, named(&m, "B").id())));

        let (m, r) = d.merge(&[&a, &b], MergeOptions { join: false, ..MergeOptions::default() });
        assert_eq!((count(&m, "IFCPROJECT"), count(&m, "IFCSITE"), count(&m, "IFCBUILDINGSTOREY")), (1, 2, 2), "{schema}");
        assert!(r.models[1].joined.is_empty());
    }
}

#[test]
fn storeys_at_another_height_stay_apart() {
    let d = Dir::new("height");
    let a = d.write("a.ifc", building("IFC4", "mm", 1000.0, "A"));
    let mut spec = building("IFC4", "mm", 1000.0, "B");
    spec["ops"][0]["elevation"] = json!(3100);
    let b = d.write("b.ifc", spec);
    let (m, _) = d.merge(&[&a, &b], MergeOptions::default());
    assert_eq!((count(&m, "IFCBUILDING"), count(&m, "IFCBUILDINGSTOREY")), (1, 2));
}

#[test]
fn numbers_are_converted_to_the_units_of_the_first_file() {
    let d = Dir::new("units");
    for schema in ["IFC2X3", "IFC4", "IFC4X3_ADD2"] {
        let a = d.write("a.ifc", building(schema, "mm", 1000.0, "A"));
        let b = d.write("b.ifc", building(schema, "ft", 1.0 / 0.3048, "B"));
        // an arc from 0 to 90 degrees, given in degrees, a length in millimetres of its own, and a weight
        d.append(&b, "#9001=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n#9002=IFCPROPERTYSINGLEVALUE('Own',$,IFCLENGTHMEASURE(12.5),#9001);\n#9003=IFCPROPERTYSINGLEVALUE('Feet',$,IFCPOSITIVELENGTHMEASURE(1.),$);\n\
            #9004=IFCQUANTITYAREA('Area',$,$,100.);\n#9005=IFCMEASUREWITHUNIT(IFCLENGTHMEASURE(1.),#9001);\n");
        let (m, r) = d.merge(&[&a, &b], MergeOptions::default());
        assert!(r.models[1].converted, "{schema}");
        assert_eq!(count(&m, "IFCBUILDINGSTOREY"), 1, "9.84252 ft are 3 m");
        assert!(near(corners(&m, named(&m, "A").id()), corners(&m, named(&m, "B").id())), "{schema}");
        let property = |name: &str| {
            let all: Vec<f64> = m.iter().filter(|e| e.type_name().starts_with("IFCPROPERTYSINGLE") && e.args().unwrap()[0].as_str().as_deref() == Some(name)).map(|e| match &e.args().unwrap()[2] {
                Value::Typed(_, v) => v.as_f64().unwrap(),
                v => panic!("{v:?}"),
            }).collect();
            all
        };
        assert_eq!(property("Gap"), [50.0, 50.0], "{schema}: without rounding");
        assert_eq!(property("Feet"), [304.8]);
        assert_eq!(property("Own"), [12.5], "it has a unit of its own");
        assert!(m.iter().any(|e| e.type_name() == "IFCMEASUREWITHUNIT" && String::from_utf8_lossy(e.raw_args()).starts_with("(IFCLENGTHMEASURE(1.),")));
        assert!(m.iter().filter(|e| String::from_utf8_lossy(e.raw_args()).contains("'6.0 #1'")).count() == 2, "text stays");
    }
}

#[test]
fn angles_on_a_circle_are_converted() {
    let d = Dir::new("angles");
    let a = d.write("a.ifc", building("IFC4", "m", 1.0, "A"));
    let b = d.write("b.ifc", building("IFC4", "m", 1.0, "B"));
    let text = std::fs::read_to_string(&b).unwrap();
    let radian = text.lines().find(|l| l.contains(".PLANEANGLEUNIT.")).unwrap();
    let id = radian.split('=').next().unwrap();
    let degree = format!("#9101=IFCDIMENSIONALEXPONENTS(0,0,0,0,0,0,0);\n#9102=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);\n#9103=IFCMEASUREWITHUNIT(IFCPLANEANGLEMEASURE(0.0174532925199433),#9102);\n{id}=IFCCONVERSIONBASEDUNIT(#9101,.PLANEANGLEUNIT.,'DEGREE',#9103);");
    std::fs::write(&b, text.replace(radian, &degree)).unwrap();
    d.append(&b, "#9201=IFCCARTESIANPOINT((0.,0.));\n#9202=IFCAXIS2PLACEMENT2D(#9201,$);\n#9203=IFCCIRCLE(#9202,2.);\n#9204=IFCTRIMMEDCURVE(#9203,(IFCPARAMETERVALUE(0.)),(IFCPARAMETERVALUE(180.)),.T.,.PARAMETER.);\n\
        #9205=IFCDIRECTION((1.,0.));\n#9206=IFCVECTOR(#9205,1.);\n#9207=IFCLINE(#9201,#9206);\n#9208=IFCTRIMMEDCURVE(#9207,(IFCPARAMETERVALUE(0.)),(IFCPARAMETERVALUE(180.)),.T.,.PARAMETER.);\n");
    let (m, _) = d.merge(&[&a, &b], MergeOptions::default());
    let ends: Vec<f64> = m.by_type("IFCTRIMMEDCURVE").map(|e| match &e.args().unwrap()[2].as_list().unwrap()[0] {
        Value::Typed(_, v) => v.as_f64().unwrap(),
        v => panic!("{v:?}"),
    }).collect();
    assert!((ends[0] - std::f64::consts::PI).abs() < 1e-12, "{ends:?}");
    assert_eq!(ends[1], 180.0, "on a line it is no angle");
}

#[test]
fn models_stand_at_their_places_on_the_map() {
    let d = Dir::new("map");
    let at = |file: &PathBuf, east: f64, rotation: f64, crs: &str| {
        let mut ed = Editor::open(file).unwrap();
        ed.call("set_map_position", &json!({"op": "set_map_position", "crs": crs, "east": east, "north": 5334000.0, "height": 500, "rotation": rotation}), &[]).unwrap();
        ed.save(None).unwrap();
    };
    for schema in ["IFC2X3", "IFC4", "IFC4X3_ADD2"] {
        let a = d.write("a.ifc", building(schema, "mm", 1000.0, "A"));
        let b = d.write("b.ifc", building(schema, "mm", 1000.0, "B"));
        // only one knows its place: it is the one of all
        at(&b, 691010.0, 90.0, "EPSG:25832");
        let (m, r) = d.merge(&[&a, &b], MergeOptions::default());
        assert!((MapPosition::of(&m).unwrap().origin().unwrap().x - 691010.0).abs() < 1e-6);
        assert!(r.warnings[0].contains("a.ifc does not say where it is"), "{r:?}");
        assert!(near(corners(&m, named(&m, "A").id()), corners(&m, named(&m, "B").id())));
        // both: B begins 10 m further east and goes north
        at(&a, 691000.0, 0.0, "EPSG:25832");
        let (m, r) = d.merge(&[&a, &b], MergeOptions::default());
        assert!(r.models[1].moved && r.warnings.is_empty(), "{r:?}");
        let (wa, wb) = (corners(&m, named(&m, "A").id()), corners(&m, named(&m, "B").id()));
        assert!(near(wb, [10.0 - wa[4], wa[0], wa[2], 10.0 - wa[1], wa[3], wa[5]]), "{schema} {wa:?} {wb:?}");
        assert!((MapPosition::of(&m).unwrap().origin().unwrap().x - 691000.0).abs() < 1e-6);
        assert!(count(&m, "IFCMAPCONVERSION") <= 1 && count(&m, "IFCPROJECTEDCRS") <= 1);
        // not asked for, or not possible
        let (m, r) = d.merge(&[&a, &b], MergeOptions { map: false, ..MergeOptions::default() });
        assert!(!r.models[1].moved && near(corners(&m, named(&m, "A").id()), corners(&m, named(&m, "B").id())));
        at(&b, 691010.0, 90.0, "EPSG:31468");
        let (_, r) = d.merge(&[&a, &b], MergeOptions::default());
        assert!(!r.models[1].moved && r.warnings[0].contains("another coordinate reference system"), "{r:?}");
    }
}

#[test]
fn a_file_merged_with_itself_has_every_object_twice() {
    let d = Dir::new("twice");
    let a = d.write("a.ifc", building("IFC4", "mm", 1000.0, "A"));
    let (m, r) = d.merge(&[&a, &a, &a], MergeOptions::default());
    assert_eq!((count(&m, "IFCWALL"), count(&m, "IFCBUILDINGSTOREY")), (3, 1));
    assert!(r.models[1].new_guids > 0 && r.models[1].new_guids == r.models[2].new_guids);
    let mut guids: Vec<String> = m.iter().filter_map(|e| Some(String::from_utf8_lossy(ifcnext_edit::raw::guid_of(e.raw_args())?).into_owned())).collect();
    let all = guids.len();
    guids.sort();
    guids.dedup();
    assert_eq!(guids.len(), all);
    // the same again gives the same file
    let first = m.bytes().to_vec();
    assert_eq!(d.merge(&[&a, &a, &a], MergeOptions::default()).0.bytes(), first);
}

#[test]
fn a_global_id_of_a_wrong_length_is_still_the_only_one() {
    let d = Dir::new("odd-guids");
    let a = d.write("a.ifc", building("IFC4", "mm", 1000.0, "A"));
    d.append(&a, "#9301=IFCBUILDINGELEMENTPROXY('short',$,'P',$,$,$,$,$,$);\n#9302=IFCBUILDINGELEMENTPROXY( 'one that is much longer than 22',$,'P',$,$,$,$,$,$);\n");
    let (m, r) = d.merge(&[&a, &a], MergeOptions::default());
    let ids: Vec<String> = m.by_type("IFCBUILDINGELEMENTPROXY").map(|e| e.args().unwrap()[0].as_str().unwrap().into_owned()).collect();
    assert_eq!(ids.len(), 4);
    assert_eq!(ids.iter().filter(|g| *g == "short").count(), 1, "{ids:?}");
    assert_eq!(ids.iter().collect::<std::collections::HashSet<_>>().len(), 4, "{ids:?}");
    assert!(r.models[1].new_guids >= 2);
}

#[test]
fn a_list_of_values_is_there_once() {
    let d = Dir::new("enumerations");
    let status = |file: &PathBuf, values: &str| {
        d.append(file, &format!("#9301=IFCPROPERTYENUMERATION('Status',({values}),$);\n#9302=IFCPROPERTYENUMERATEDVALUE('Status',$,(IFCLABEL('NEW')),#9301);\n#9303=IFCPROPERTYSET('{}',$,'P',$,(#9302));\n", ifcnext_write::guid::from_key(values)));
    };
    let a = d.write("a.ifc", building("IFC4", "mm", 1000.0, "A"));
    let b = d.write("b.ifc", building("IFC4", "mm", 1000.0, "B"));
    status(&a, "IFCLABEL('NEW'),IFCLABEL('OLD')");
    status(&b, "IFCLABEL('NEW'),IFCLABEL('OTHER')");
    let (m, r) = d.merge(&[&a, &b, &a, &b], MergeOptions::default());
    let of = |id: u64| m.args(id).unwrap();
    let lists: Vec<String> = m.by_type("IFCPROPERTYENUMERATION").map(|e| of(e.id())[0].as_str().unwrap().into_owned()).collect();
    assert_eq!(lists, ["Status", "Status 2"]);
    // each value still names the list of its file
    let named: Vec<u64> = m.by_type("IFCPROPERTYENUMERATEDVALUE").map(|e| of(e.id())[3].as_ref().unwrap()).collect();
    assert_eq!(named.len(), 4);
    assert!(named[0] == named[2] && named[1] == named[3] && named[0] != named[1], "{named:?}");
    assert!(r.warnings.iter().any(|w| w.contains("named \"Status 2\"")), "{:?}", r.warnings);
}

#[test]
fn contexts_and_units_that_only_a_later_file_has_come_along() {
    let d = Dir::new("project");
    let a = d.write("a.ifc", building("IFC4", "mm", 1000.0, "A"));
    let b = d.write("b.ifc", building("IFC4", "mm", 1000.0, "B"));
    let text = std::fs::read_to_string(&b).unwrap();
    let project = text.lines().find(|l| l.contains("=IFCPROJECT(")).unwrap();
    let units = text.lines().find(|l| l.contains("=IFCUNITASSIGNMENT(")).unwrap();
    let (more, unit) = (project.replace("(#", "(#9301,#"), units.replace("((#", "((#9302,#"));
    std::fs::write(&b, text.replace(project, &more).replace(units, &unit)).unwrap();
    d.append(&b, "#9301=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Plan',2,1.E-3,#9303,$);\n#9303=IFCAXIS2PLACEMENT2D(#9304,$);\n#9304=IFCCARTESIANPOINT((0.,0.));\n#9302=IFCSIUNIT(*,.THERMODYNAMICTEMPERATUREUNIT.,$,.DEGREE_CELSIUS.);\n");
    let (m, _) = d.merge(&[&a, &b], MergeOptions::default());
    let project = m.by_type("IFCPROJECT").next().unwrap().args().unwrap();
    let contexts = project[7].as_refs();
    assert_eq!(contexts.len(), 2);
    assert_eq!(m.args(contexts[1]).unwrap()[1].as_str().as_deref(), Some("Plan"));
    assert!(m.args(project[8].as_ref().unwrap()).unwrap()[0].as_refs().iter().any(|&u| m.get(u).unwrap().to_step().contains("DEGREE_CELSIUS")));
}

#[test]
fn what_cannot_be_merged_is_refused() {
    let d = Dir::new("refused");
    let a = d.write("a.ifc", building("IFC4", "mm", 1000.0, "A"));
    let b = d.write("b.ifc", building("IFC2X3", "mm", 1000.0, "B"));
    let out = d.0.join("out.ifc");
    let error = |files: &[&PathBuf], out: &Path| merge(&files.iter().map(|p| p.to_path_buf()).collect::<Vec<_>>(), Some(out), &MergeOptions::default()).unwrap_err();
    assert!(error(&[&a, &b], &out).message.contains("only files of one schema"));
    assert!(error(&[&a], &out).message.contains("two files or more"));
    assert!(error(&[&a, &a], &a).message.contains("one of the files to merge"));
    assert!(error(&[&a, &d.0.join("none.ifc")], &out).message.contains("none.ifc"));
    std::fs::write(&out, "kept").unwrap();
    assert_eq!(error(&[&a, &a], &out).kind, ErrorKind::Exists);
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "kept");
    // without an output nothing is written, and the numbers are the same
    let files = [a.clone(), a.clone()];
    let counted = merge(&files, None, &MergeOptions::default()).unwrap();
    let written = merge(&files, Some(&out), &MergeOptions { overwrite: true, ..MergeOptions::default() }).unwrap();
    assert_eq!((counted.entities, counted.bytes, counted.models), (written.entities, written.bytes, written.models));
}
