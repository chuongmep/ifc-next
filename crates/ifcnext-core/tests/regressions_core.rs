//! Regression tests for the STEP lexer, the query engine, the saved index
//! and property-set indexing.

use ifcnext_core::query::{Filter, RecordBuilder, NeededFields, Query, FieldValue};
use ifcnext_core::{decode_string, index_path_for, parse_args, Model, OpenOptions};

fn file(data: &str) -> Vec<u8> {
    format!("ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC4'));ENDSEC;\nDATA;\n{data}\nENDSEC;\nEND-ISO-10303-21;\n").into_bytes()
}

fn model(data: &str) -> Model {
    Model::from_bytes(file(data)).unwrap()
}

fn ids(m: &Model, filters: &[&str]) -> Vec<u64> {
    let q = Query { filters: filters.iter().map(|f| Filter::parse(f).unwrap()).collect(), ..Query::default() };
    let mut v = vec![];
    q.run(m, |r| {
        v.push(r.id);
        true
    })
    .unwrap();
    v
}

// ------------------------------------------------------------------ query

#[test]
fn numeric_equality_is_exact_for_integers() {
    let m = model(
        "#10=IFCWALL('4aS3BCk291UvhgP2a6eflL',$,'W1',$,$,$,$,'1000000001',$);
#11=IFCWALL('5aS3BCk291UvhgP2a6eflL',$,'W2',$,$,$,$,'1000000002',$);
#12=IFCWALL('6aS3BCk291UvhgP2a6eflL',$,'W3',$,$,$,$,'1e3',$);
#2000000001=IFCWALL('7aS3BCk291UvhgP2a6eflL',$,'W4',$,$,$,$,$,$);
#2000000002=IFCWALL('8aS3BCk291UvhgP2a6eflL',$,'W5',$,$,$,$,$,$);",
    );
    assert_eq!(ids(&m, &["id=2000000001"]), vec![2000000001]);
    assert_eq!(ids(&m, &["id!=2000000001"]), vec![10, 11, 12, 2000000002]);
    assert_eq!(ids(&m, &["tag=1000000001"]), vec![10]);
    assert_eq!(ids(&m, &["tag='1000000002'"]), vec![11]);
    assert_eq!(ids(&m, &["tag>1000000001"]), vec![11]);
    // reals still compare numerically
    assert_eq!(ids(&m, &["tag=1000"]), vec![12]);
    assert_eq!(ids(&m, &["tag=1000.0"]), vec![12]);
}

#[test]
fn real_equality_uses_a_tight_tolerance() {
    let m = model(
        "#1=IFCPROPERTYSINGLEVALUE('A',$,IFCREAL(0.30000000000000004),$);
#2=IFCPROPERTYSINGLEVALUE('B',$,IFCREAL(1.0000001),$);
#3=IFCPROPERTYSET('9aS3BCk291UvhgP2a6eflL',$,'P',$,(#1,#2));
#4=IFCRELDEFINESBYPROPERTIES('AaS3BCk291UvhgP2a6eflL',$,$,$,(#10),#3);
#10=IFCWALL('4aS3BCk291UvhgP2a6eflL',$,'W1',$,$,$,$,$,$);",
    );
    assert_eq!(ids(&m, &["P.A=0.3"]), vec![10]);
    assert_eq!(ids(&m, &["P.B=1"]), Vec::<u64>::new());
    assert_eq!(ids(&m, &["P.B=1.0000001"]), vec![10]);
}

#[test]
fn nan_and_inf_text_is_not_a_number() {
    let m = model(
        "#10=IFCWALL('4aS3BCk291UvhgP2a6eflL',$,'NaN',$,$,$,$,$,$);
#11=IFCWALL('5aS3BCk291UvhgP2a6eflL',$,'inf',$,$,$,$,$,$);
#12=IFCWALL('6aS3BCk291UvhgP2a6eflL',$,'W',$,$,$,$,$,$);",
    );
    assert_eq!(ids(&m, &["name=NaN"]), vec![10]);
    assert_eq!(ids(&m, &["name=nan"]), vec![10]);
    assert_eq!(ids(&m, &["name!=NaN"]), vec![11, 12]);
    assert_eq!(ids(&m, &["name=inf"]), vec![11]);
    assert_eq!(FieldValue::Str("NaN".into()).as_num(), None);
    assert_eq!(FieldValue::Str("-infinity".into()).as_num(), None);
    assert_eq!(FieldValue::Str(" 2.5 ".into()).as_num(), Some(2.5));
}

#[test]
fn question_mark_is_a_wildcard_after_an_operator() {
    let f = Filter::parse("name=W?").unwrap();
    assert_eq!((f.field.as_str(), f.value.as_str()), ("name", "W?"));
    let m = model(
        "#10=IFCWALL('4aS3BCk291UvhgP2a6eflL',$,'W1',$,$,$,$,$,$);
#11=IFCWALL('5aS3BCk291UvhgP2a6eflL',$,'W22',$,$,$,$,$,$);
#12=IFCWALL('6aS3BCk291UvhgP2a6eflL',$,$,$,$,$,$,$,$);",
    );
    assert_eq!(ids(&m, &["name=W?"]), vec![10]);
    assert_eq!(ids(&m, &["name!=W?"]), vec![11, 12]);
    assert_eq!(ids(&m, &["name?"]), vec![10, 11]);
    assert_eq!(ids(&m, &["!name?"]), vec![12]);
    assert!(Filter::parse("?").is_err());
}

#[test]
fn spatial_elements_have_no_tag() {
    let m = model(
        "#1=IFCSITE('0aS3BCk291UvhgP2a6eflL',$,'S',$,$,$,$,'Site long name',.ELEMENT.,$,$,$,$,$);
#2=IFCBUILDING('1aS3BCk291UvhgP2a6eflL',$,'B',$,$,$,$,'Building long name',.ELEMENT.,$,$,$);
#3=IFCBUILDINGSTOREY('2aS3BCk291UvhgP2a6eflL',$,'Level 1',$,$,$,$,'Ground floor long name',.ELEMENT.,0.);
#4=IFCSPACE('3aS3BCk291UvhgP2a6eflL',$,'101',$,$,$,$,'Office',.ELEMENT.,$,$);
#10=IFCWALL('4aS3BCk291UvhgP2a6eflL',$,'W1',$,$,$,$,'T-10',.STANDARD.);
#11=IFCPROXY('5aS3BCk291UvhgP2a6eflL',$,'X',$,$,$,$,.PRODUCT.,'P-1');",
    );
    let ix = RecordBuilder::new(&m, NeededFields::all());
    for id in 1..=4 {
        assert_eq!(ix.record(&m.get(id).unwrap()).get("tag"), Some(&FieldValue::Null), "#{id}");
    }
    assert_eq!(ix.record(&m.get(10).unwrap()).get("tag"), Some(&FieldValue::Str("T-10".into())));
    assert_eq!(ix.record(&m.get(11).unwrap()).get("tag"), Some(&FieldValue::Str("P-1".into())));
    assert_eq!(ids(&m, &["tag~long"]), Vec::<u64>::new());
}

#[test]
fn property_set_definition_set_is_indexed() {
    // IFC4: RelatingPropertyDefinition may be an IfcPropertySetDefinitionSet
    let m = model(
        "#10=IFCWALL('4aS3BCk291UvhgP2a6eflL',$,'W1',$,$,$,$,$,$);
#20=IFCPROPERTYSINGLEVALUE('IsExternal',$,IFCBOOLEAN(.T.),$);
#21=IFCPROPERTYSINGLEVALUE('FireRating',$,IFCLABEL('EI30'),$);
#22=IFCPROPERTYSET('9aS3BCk291UvhgP2a6eflL',$,'Pset_A',$,(#20));
#23=IFCPROPERTYSET('AaS3BCk291UvhgP2a6eflL',$,'Pset_B',$,(#21));
#24=IFCRELDEFINESBYPROPERTIES('BaS3BCk291UvhgP2a6eflL',$,$,$,(#10),(#22,#23));
#11=IFCWALL('5aS3BCk291UvhgP2a6eflL',$,'W2',$,$,$,$,$,$);
#25=IFCRELDEFINESBYPROPERTIES('CaS3BCk291UvhgP2a6eflL',$,$,$,(#11),IFCPROPERTYSETDEFINITIONSET((#23)));",
    );
    let ix = ifcnext_core::meta::pset_index(&m);
    assert_eq!(ix.get(&10), Some(&vec![22, 23]));
    assert_eq!(ix.get(&11), Some(&vec![23]));
    assert_eq!(ids(&m, &["Pset_B.FireRating=EI30"]), vec![10, 11]);
    assert_eq!(ids(&m, &["Pset_A.IsExternal=true"]), vec![10]);
    let j = ifcnext_core::meta::properties_json(&m, &ix, 10);
    assert_eq!(j, r#"{"Pset_A":{"IsExternal":true},"Pset_B":{"FireRating":"EI30"}}"#);
}

// ------------------------------------------------------------------ lexer

#[test]
fn missing_and_extra_commas_are_syntax_errors() {
    for bad in ["((1.,,2.))", "(#1,,'a')", "(#1 'a' $)", "(,1)", "(1,)", "((1 2))", "(IFCX(#1,,'a'))", "(IFCX(#1 'a' $))", "(IFCX(1,))"] {
        assert!(parse_args(bad.as_bytes()).is_err(), "{bad} must be rejected");
    }
    for good in ["()", "(())", "( 1 , ( 2. , 3. ) , $ )", "(IFCX(1,'a'),IFCY())", "(1 /* c */ , 2)"] {
        assert!(parse_args(good.as_bytes()).is_ok(), "{good} must parse");
    }
    // complex entity instances: partial entities without separators
    let a = parse_args(b"(IFCA(1)IFCB('x', 2))").unwrap();
    assert_eq!(a.len(), 2);
    let m = model("#1=IFCCARTESIANPOINT((1.,,2.));\n#2=IFCX(#1,,'a');\n#3=IFCX(#1 'a' $);\n#4=IFCX(1.5,(1,2,3));");
    for id in 1..=3 {
        assert!(m.args(id).is_err(), "#{id}");
    }
    assert!(m.args(4).is_ok());
}

#[test]
fn bundled_files_still_parse() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut n = 0;
    for dir in ["data", "fixtures/upstream"] {
        for e in std::fs::read_dir(root.join(dir)).unwrap() {
            let p = e.unwrap().path();
            if p.extension().is_none_or(|x| x != "ifc") || p.file_name().is_some_and(|f| f == "broken.ifc") {
                continue;
            }
            let m = Model::open_with(&p, &OpenOptions::default()).unwrap();
            for e in m.iter() {
                e.args().unwrap_or_else(|er| panic!("{}: {}", p.display(), er.0));
            }
            n += 1;
        }
    }
    assert!(n > 3);
}

#[test]
fn utf8_bom_is_accepted() {
    let mut b = b"\xEF\xBB\xBF".to_vec();
    b.extend_from_slice(&file("#1=IFCX('a');\n#2=IFCY(#1);"));
    let m = Model::from_bytes(b.clone()).unwrap();
    assert_eq!(m.header.schemas, vec!["IFC4"]);
    assert_eq!(m.type_of(2), Some("IFCY"));
    assert_eq!(m.args(2).unwrap()[0].as_ref(), Some(1));
    // offsets are relative to the whole buffer
    assert_eq!(&m.bytes()[m.get(1).unwrap().offset()..][..3], b"#1=");
    // from disk, with a saved index
    let dir = std::env::temp_dir().join(format!("ifcnext_bom_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("bom.ifc");
    std::fs::write(&p, &b).unwrap();
    let o = OpenOptions { use_index: false, write_index: true, index_path: Some(index_path_for(&p)) };
    drop(Model::open_with(&p, &o).unwrap());
    let m = Model::open(&p).unwrap();
    assert_eq!(m.header.schemas, vec!["IFC4"]);
    assert_eq!(m.get(2).unwrap().to_step(), "#2=IFCY(#1);");
    drop(m);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn latin1_strings_are_decoded() {
    // ISO-8859-1 bytes from old exporters: "Café", "Größe"
    assert_eq!(decode_string(b"Caf\xE9"), "Café");
    assert_eq!(decode_string(b"Gr\xF6\xDFe ''x''"), "Größe 'x'");
    assert_eq!(decode_string(b"\xE9\\X\\E9"), "éé");
    // valid UTF-8 stays UTF-8
    assert_eq!(decode_string("Café".as_bytes()), "Café");
    assert_eq!(decode_string("Caf\u{e9} ''".as_bytes()), "Café '");
    let mut b = file("#1=IFCX('Caf\u{1}');");
    let at = b.iter().position(|&c| c == 1).unwrap();
    b[at] = 0xE9;
    let m = Model::from_bytes(b).unwrap();
    assert_eq!(m.args(1).unwrap()[0].as_str().unwrap(), "Café");
}

#[test]
fn s_escape_before_doubled_apostrophe() {
    // ISO 10303-21: \S\ adds 0x80 to the next character; an apostrophe in a
    // string is written `''`, so `\S\''` is 0x27 + 0x80 = U+00A7 '§'
    assert_eq!(decode_string(b"\\S\\''"), "\u{a7}");
    assert_eq!(decode_string(b"a\\S\\''b"), "a\u{a7}b");
    // and a backslash `\\`: 0x5C + 0x80 = U+00DC 'Ü'
    assert_eq!(decode_string(b"\\S\\\\\\"), "\u{dc}");
    assert_eq!(decode_string(b"\\S\\i"), "é");
    let a = parse_args(b"('\\S\\''')").unwrap();
    assert_eq!(a[0].as_str().unwrap(), "\u{a7}");
}

// ------------------------------------------------------------------ index

fn set_mtime(p: &std::path::Path, t: std::time::SystemTime) {
    std::fs::OpenOptions::new().write(true).open(p).unwrap().set_modified(t).unwrap();
}

#[test]
fn saved_index_is_rejected_after_same_size_edit() {
    let dir = std::env::temp_dir().join(format!("ifcnext_stale_idx_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("m.ifc");
    std::fs::write(&p, file("#1=IFCWALL('aaa');\n#2=IFCSLAB('bbb');")).unwrap();
    let o = OpenOptions { use_index: false, write_index: true, index_path: Some(index_path_for(&p)) };
    drop(Model::open_with(&p, &o).unwrap());
    assert!(index_path_for(&p).exists());
    let mtime = std::fs::metadata(&p).unwrap().modified().unwrap();
    // same size, same mtime, different types
    std::fs::write(&p, file("#1=IFCSLAB('aaa');\n#2=IFCWALL('bbb');")).unwrap();
    set_mtime(&p, mtime);
    let m = Model::open(&p).unwrap();
    assert_eq!(m.type_of(1), Some("IFCSLAB"));
    assert_eq!(m.type_of(2), Some("IFCWALL"));
    drop(m);
    // many entities: an edit of one that the offset spot-check does not
    // sample is caught by the content fingerprint
    let body = |t7: &str| (1..1000).map(|i| format!("#{i}={}('x');\n", if i == 7 { t7 } else { "IFCWALL" })).collect::<String>();
    std::fs::write(&p, file(&body("IFCSLAB"))).unwrap();
    drop(Model::open_with(&p, &o).unwrap());
    let mtime = std::fs::metadata(&p).unwrap().modified().unwrap();
    std::fs::write(&p, file(&body("IFCBEAM"))).unwrap();
    set_mtime(&p, mtime);
    let m = Model::open(&p).unwrap();
    assert_eq!(m.type_of(7), Some("IFCBEAM"));
    assert_eq!(m.count_of("IFCSLAB"), 0);
    drop(m);
    // an unchanged file still uses the index and gives the same result
    drop(Model::open_with(&p, &o).unwrap());
    let m = Model::open(&p).unwrap();
    assert_eq!(m.type_of(7), Some("IFCBEAM"));
    assert_eq!(m.count_of("IFCWALL"), 998);
    drop(m);
    let _ = std::fs::remove_dir_all(&dir);
}

// ------------------------------------------------------------ hostile input

#[test]
fn hostile_fan_out_file_is_read_fast() {
    // self-referencing material lists (H4), complex properties (H5) and
    // derived units (M5, M6): each walk visits an entity at most once
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hostile/fanout.ifc");
    let m = Model::open_with(&p, &OpenOptions::default()).unwrap();
    let t = std::time::Instant::now();
    let mut recs = vec![];
    Query { types: vec!["IfcWall".into()], ..Query::default() }
        .run(&m, |r| {
            recs.push(r.clone());
            true
        })
        .unwrap();
    assert_eq!(recs.len(), 2);
    for r in &recs {
        assert_eq!(r.get("material"), Some(&FieldValue::Str("Concrete".into())));
        assert_eq!(r.get("Pset_Hostile.c: a"), Some(&FieldValue::Str("x".into())));
        assert_eq!(r.get("Pset_Hostile.L1: L2: L3: L4: a"), Some(&FieldValue::Str("x".into())));
        assert_eq!(r.props.len(), 2, "{:?}", r.props);
    }
    let units = ifcnext_core::units::Units::of(&m);
    assert_eq!(units.symbol("POWERUNIT"), Some("W"));
    for t in ["USERDEFINED", "THERMALTRANSMITTANCEUNIT", "HEATFLUXDENSITYUNIT"] {
        assert_eq!(units.symbol(t), None, "{t}");
    }
    let ix = ifcnext_core::meta::pset_index(&m);
    let j = ifcnext_core::meta::properties_json(&m, &ix, 10);
    assert!(j.contains("\"c: a\":\"x\""), "{j}");
    assert!(t.elapsed().as_secs() < 1, "{:?}", t.elapsed());
}

// ------------------------------------------------------------------ fields

#[test]
fn glob_star_is_never_eaten_by_a_literal_star() {
    use ifcnext_core::query::wildcard;
    assert!(wildcard("a*bc", "a*c"));
    assert!(wildcard("a*bc", "a*"));
    assert!(wildcard("*", "*"));
    assert!(wildcard("a?bc", "a*c"));
    assert!(!wildcard("a?bc", "a?c"));
    assert!(!wildcard("a*bc", "a*d"));
    assert!(wildcard("x*y", "x?y"));
}

#[test]
fn tag_is_decided_by_entity_type() {
    let m = model(
        "#1=IFCTASK('0aS3BCk291UvhgP2a6eflL',$,'T',$,$,$,$,'IN PROGRESS',$,.F.,$,$,$);
#2=IFCWALLTYPE('1aS3BCk291UvhgP2a6eflL',$,'WT',$,$,$,$,'TAG1',$,.STANDARD.);
#3=IFCWALLTYPE('2aS3BCk291UvhgP2a6eflL',$,'WT2',$,$,(#9),$,'TAG2',$,.STANDARD.);
#4=IFCCOSTSCHEDULE('3aS3BCk291UvhgP2a6eflL',$,'C',$,$,$,$,'APPROVED',$,$);
#5=IFCTASKTYPE('4aS3BCk291UvhgP2a6eflL',$,'TT',$,$,$,$,'long description',$,$,.CONSTRUCTION.,$);
#6=IFCDOORSTYLE('5aS3BCk291UvhgP2a6eflL',$,'DS',$,$,$,$,'D-1',.PANEL.,.WOOD.,.F.,.F.);
#7=IFCLABORRESOURCETYPE('6aS3BCk291UvhgP2a6eflL',$,'LR',$,$,$,$,'long description',$,$,$,.GENERAL.);
#8=IFCWALL('7aS3BCk291UvhgP2a6eflL',$,'W',$,$,$,$,'T-8',.STANDARD.);
#9=IFCPROPERTYSET('8aS3BCk291UvhgP2a6eflL',$,'P',$,());",
    );
    let ix = RecordBuilder::new(&m, NeededFields::all());
    let tag = |id| ix.record(&m.get(id).unwrap()).get("tag").cloned();
    for id in [1, 4, 5, 7] {
        assert_eq!(tag(id), Some(FieldValue::Null), "#{id} has no Tag");
    }
    assert_eq!(tag(2), Some(FieldValue::Str("TAG1".into())));
    assert_eq!(tag(3), Some(FieldValue::Str("TAG2".into())), "with property sets too");
    assert_eq!(tag(6), Some(FieldValue::Str("D-1".into())));
    assert_eq!(tag(8), Some(FieldValue::Str("T-8".into())));
}

#[test]
fn built_in_field_names_are_case_insensitive() {
    let m = model(
        "#1=IFCBUILDINGSTOREY('0aS3BCk291UvhgP2a6eflL',$,'Level 1',$,$,$,$,$,.ELEMENT.,0.);
#2=IFCWALL('1aS3BCk291UvhgP2a6eflL',$,'W1',$,$,$,$,'007',$);
#3=IFCWALL('2aS3BCk291UvhgP2a6eflL',$,'W2',$,$,$,$,'7',$);
#4=IFCRELCONTAINEDINSPATIALSTRUCTURE('3aS3BCk291UvhgP2a6eflL',$,$,$,(#2),#1);",
    );
    assert_eq!(ids(&m, &["Name=W1"]), vec![2]);
    assert_eq!(ids(&m, &["NAME=w1"]), vec![2]);
    assert_eq!(ids(&m, &["Tag=7"]), vec![2, 3]);
    // the index a field needs follows its name in any case
    let q = Query { types: vec!["IfcWall".into()], filters: vec![Filter::parse("Storey=Level 1").unwrap()], select: Some(vec!["Name".into()]), limit: None };
    let mut out = vec![];
    q.run(&m, |r| {
        out.push(r.to_json(q.select.as_deref()));
        true
    })
    .unwrap();
    assert_eq!(out, [r#"{"Name":"W1"}"#]);
}

// ------------------------------------------- one bad entity, one odd value

#[test]
fn one_bad_global_id_does_not_hide_the_type() {
    for bad in ["'short'", "$"] {
        let m = model(&format!(
            "#10=IFCWALL({bad},$,'W1',$,$,$,#50,$,$);
#11=IFCWALL('5aS3BCk291UvhgP2a6eflL',$,'W2',$,$,$,#50,$,$);
#50=IFCPRODUCTDEFINITIONSHAPE($,$,());
#60=IFCPERSON('jd','x',$,$,$,$,$,$);"
        ));
        assert_eq!(ifcnext_core::query::object_types(&m), ["IFCWALL"], "{bad}");
        assert!(ids(&m, &["name=W2"]).contains(&11), "{bad}");
        let k = ifcnext_core::geom::Kernel::new(&m, Default::default());
        assert_eq!(k.products(), [10, 11], "{bad}");
    }
}

#[test]
fn property_set_names_may_contain_dots() {
    let m = model(
        "#1=IFCPROJECT('0aS3BCk291UvhgP2a6eflL',$,'P',$,$,$,$,$,#2);
#2=IFCUNITASSIGNMENT((#3));
#3=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);
#10=IFCWALL('4aS3BCk291UvhgP2a6eflL',$,'W1',$,$,$,$,$,$);
#20=IFCPROPERTYSINGLEVALUE('IsExternal',$,IFCBOOLEAN(.T.),$);
#21=IFCPROPERTYSINGLEVALUE('Depth',$,IFCLENGTHMEASURE(5.),$);
#22=IFCPROPERTYSINGLEVALUE('v1.2',$,IFCLENGTHMEASURE(7.),$);
#30=IFCPROPERTYSET('1aS3BCk291UvhgP2a6eflL',$,'Acme.Common',$,(#20,#21));
#31=IFCPROPERTYSET('2aS3BCk291UvhgP2a6eflL',$,'Plain',$,(#22));
#40=IFCRELDEFINESBYPROPERTIES('5aS3BCk291UvhgP2a6eflL',$,$,$,(#10),#30);
#41=IFCRELDEFINESBYPROPERTIES('6aS3BCk291UvhgP2a6eflL',$,$,$,(#10),#31);",
    );
    assert_eq!(ids(&m, &["Acme.Common.IsExternal=true"]), [10]);
    assert_eq!(ids(&m, &["acme.common.isexternal=true"]), [10]);
    assert_eq!(ids(&m, &["Plain.v1.2=7"]), [10], "a dot in the property name still works");
    assert_eq!(ids(&m, &["Acme.Other.IsExternal?"]), [0u64; 0]);
    let units = ifcnext_core::units::Units::of(&m);
    let fields = ["Acme.Common.Depth", "Plain.v1.2", "name"].map(String::from);
    let got = ifcnext_core::meta::field_units(&m, &units, &fields);
    assert_eq!(got, [("Acme.Common.Depth".into(), "mm".into()), ("Plain.v1.2".into(), "mm".into())]);
}

#[test]
fn an_infinite_property_equals_no_number() {
    let m = model(
        "#10=IFCWALL('4aS3BCk291UvhgP2a6eflL',$,'W1',$,$,$,$,$,$);
#20=IFCPROPERTYSINGLEVALUE('Big',$,IFCREAL(1.E999),$);
#30=IFCPROPERTYSET('1aS3BCk291UvhgP2a6eflL',$,'S',$,(#20));
#40=IFCRELDEFINESBYPROPERTIES('5aS3BCk291UvhgP2a6eflL',$,$,$,(#10),#30);",
    );
    assert_eq!(ids(&m, &["S.Big=5"]), [0u64; 0]);
    assert_eq!(ids(&m, &["S.Big<=5"]), [0u64; 0]);
    assert_eq!(ids(&m, &["S.Big>5"]), [10]);
}

/// An f64 holds integers up to 2^53: longer ones (codes, counters) keep their digits.
#[test]
fn long_integers_keep_their_digits() {
    let m = model(
        "#10=IFCWALL('4aS3BCk291UvhgP2a6eflL',$,'W1',$,$,$,$,$,$);
#20=IFCPROPERTYSINGLEVALUE('Code',$,IFCINTEGER(9007199254740993),$);
#21=IFCPROPERTYSINGLEVALUE('Low',$,IFCINTEGER(-9223372036854775807),$);
#22=IFCPROPERTYSINGLEVALUE('Even',$,IFCINTEGER(9007199254740992),$);
#30=IFCPROPERTYSET('1aS3BCk291UvhgP2a6eflL',$,'S',$,(#20,#21,#22));
#40=IFCRELDEFINESBYPROPERTIES('5aS3BCk291UvhgP2a6eflL',$,$,$,(#10),#30);",
    );
    let mut json = String::new();
    let q = Query { types: vec!["IfcWall".into()], select: Some(vec!["S.Code".into(), "S.Low".into(), "S.Even".into()]), ..Query::default() };
    q.run(&m, |r| {
        json = r.to_json(q.select.as_deref());
        true
    })
    .unwrap();
    assert_eq!(json, r#"{"S.Code":9007199254740993,"S.Low":-9223372036854775807,"S.Even":9007199254740992}"#);
    assert_eq!(ids(&m, &["S.Code=9007199254740993"]), [10]);
    assert_eq!(ids(&m, &["S.Code=9007199254740992"]), [0u64; 0]);
    assert_eq!(ids(&m, &["S.Code>9007199254740992"]), [10]);
}

/// The unit of an enumerated value is that of its enumeration; the columns of a table
/// have one each, so none is given for the table.
#[test]
fn enumerated_values_have_the_unit_of_their_enumeration() {
    let m = model(
        "#1=IFCPROJECT('0aS3BCk291UvhgP2a6eflL',$,'P',$,$,$,$,$,#2);
#2=IFCUNITASSIGNMENT((#3));
#3=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);
#4=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);
#5=IFCPROPERTYENUMERATION('Lengths',(IFCLENGTHMEASURE(1.),IFCLENGTHMEASURE(2.)),#4);
#6=IFCPROPERTYENUMERATION('Lengths',(IFCLENGTHMEASURE(1.),IFCLENGTHMEASURE(2.)),$);
#10=IFCWALL('4aS3BCk291UvhgP2a6eflL',$,'W1',$,$,$,$,$,$);
#20=IFCPROPERTYENUMERATEDVALUE('One',$,(IFCLENGTHMEASURE(1.)),#5);
#21=IFCPROPERTYENUMERATEDVALUE('Two',$,(IFCLENGTHMEASURE(1.),IFCLENGTHMEASURE(2.)),#5);
#22=IFCPROPERTYENUMERATEDVALUE('Plain',$,(IFCLENGTHMEASURE(1.)),#6);
#23=IFCPROPERTYENUMERATEDVALUE('None',$,(IFCLENGTHMEASURE(1.)),$);
#24=IFCPROPERTYTABLEVALUE('Table',$,(IFCLENGTHMEASURE(1.)),(IFCREAL(7.)),$,#4,$,$);
#30=IFCPROPERTYSET('1aS3BCk291UvhgP2a6eflL',$,'S',$,(#20,#21,#22,#23,#24));
#40=IFCRELDEFINESBYPROPERTIES('5aS3BCk291UvhgP2a6eflL',$,$,$,(#10),#30);",
    );
    let fields: Vec<String> = ["One", "Two", "Plain", "None", "Table"].iter().map(|p| format!("S.{p}")).collect();
    let q = Query { types: vec!["IfcWall".into()], select: Some(fields.clone()), ..Query::default() };
    let mut json = String::new();
    q.run(&m, |r| {
        json = r.to_json(q.select.as_deref());
        true
    })
    .unwrap();
    assert_eq!(json, r#"{"S.One":1000,"S.Two":[1000,2000],"S.Plain":1,"S.None":1,"S.Table":{"defining":[1],"defined":[7]}}"#);
    let units = ifcnext_core::units::Units::of(&m);
    let mm = |p: &str| (format!("S.{p}"), "mm".to_string());
    assert_eq!(ifcnext_core::meta::field_units(&m, &units, &fields), [mm("One"), mm("Two"), mm("Plain"), mm("None")]);
}
