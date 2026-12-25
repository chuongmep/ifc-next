//! `meta::properties_json` and query records read property sets the same way.

use ifcnext_core::meta;
use ifcnext_core::query::{RecordBuilder, NeededFields, FieldValue};
use ifcnext_core::Model;

fn model(data: &str) -> Model {
    let f = format!("ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC4'));ENDSEC;\nDATA;\n{data}\nENDSEC;\nEND-ISO-10303-21;\n");
    Model::from_bytes(f.into_bytes()).unwrap()
}

const DATA: &str = "#10=IFCWALL('4aS3BCk291UvhgP2a6eflL',$,'W1',$,$,$,$,$,$);
#20=IFCPROPERTYSINGLEVALUE('Label',$,IFCLABEL('x'),$);
#21=IFCPROPERTYENUMERATEDVALUE('Status',$,(IFCLABEL('NEW')),$);
#22=IFCPROPERTYENUMERATEDVALUE('Modes',$,(IFCLABEL('A'),IFCLABEL('B')),$);
#23=IFCPROPERTYSINGLEVALUE('Known',$,IFCLOGICAL(.U.),$);
#24=IFCPROPERTYSINGLEVALUE('Flag',$,.UNKNOWN.,$);
#25=IFCPROPERTYBOUNDEDVALUE('Range',$,IFCREAL(2.5),IFCLOGICAL(.U.),$,$);
#26=IFCPROPERTYLISTVALUE('One',$,(IFCINTEGER(7)),$);
#27=IFCPROPERTYSINGLEVALUE('Label',$,IFCLABEL('y'),$);
#29=IFCPROPERTYBOUNDEDVALUE('SetPoint',$,IFCREAL(3.),IFCREAL(1.),$,IFCREAL(2.));
#28=IFCPROPERTYREFERENCEVALUE('Ref',$,$,$);
#30=IFCPROPERTYSET('0aS3BCk291UvhgP2a6eflL',$,'Pset_A',$,(#20,#21,#22,#23,#24,#25,#29,#26,#28));
#31=IFCPROPERTYSET('1aS3BCk291UvhgP2a6eflL',$,$,$,(#20));
#32=IFCPROPERTYSET('2aS3BCk291UvhgP2a6eflL',$,'Pset_A',$,(#27));
#33=IFCQUANTITYLENGTH('Width',$,$,200.,$);
#34=IFCELEMENTQUANTITY('3aS3BCk291UvhgP2a6eflL',$,'Qto',$,$,(#33));
#40=IFCRELDEFINESBYPROPERTIES('5aS3BCk291UvhgP2a6eflL',$,$,$,(#10),(#30,#31,#34,#32));";

const EXPECTED: &str = r#"{"Pset_A":{"Label":"y","Status":"NEW","Modes":["A","B"],"Known":"UNKNOWN","Flag":"UNKNOWN","Range":{"upper":2.5,"lower":"UNKNOWN"},"SetPoint":{"upper":3,"lower":1,"set_point":2},"One":[7],"Ref":null},"":{"Label":"x"},"Qto":{"Width":200}}"#;

#[test]
fn properties_json_and_query_records_agree() {
    let m = model(DATA);
    let idx = meta::pset_index(&m);
    let j = meta::properties_json(&m, &idx, 10);
    assert_eq!(j, EXPECTED);

    let ix = RecordBuilder::new(&m, NeededFields::all());
    let r = ix.record(&m.get(10).unwrap());
    assert_eq!(r.to_json(Some(&["props".into()])), format!(r#"{{"props":{EXPECTED}}}"#));
    assert_eq!(r.get("Pset_A.Status"), Some(&FieldValue::Str("NEW".into())));
    assert_eq!(r.get("Pset_A.Known"), Some(&FieldValue::Str("UNKNOWN".into())));
    assert_eq!(r.get("Pset_A.Label"), Some(&FieldValue::Str("y".into())), "later set overrides");
    assert_eq!(r.get(".Label"), Some(&FieldValue::Str("x".into())), "nameless set kept as \"\"");
}

#[test]
fn duplicate_property_names_in_one_set_keep_the_last_value() {
    let m = model(
        "#10=IFCWALL('4aS3BCk291UvhgP2a6eflL',$,'W1',$,$,$,$,$,$);
#20=IFCPROPERTYSINGLEVALUE('P',$,IFCINTEGER(1),$);
#21=IFCPROPERTYSINGLEVALUE('P',$,IFCINTEGER(2),$);
#30=IFCPROPERTYSET('0aS3BCk291UvhgP2a6eflL',$,'S',$,(#20,#21));
#40=IFCRELDEFINESBYPROPERTIES('5aS3BCk291UvhgP2a6eflL',$,$,$,(#10),#30);",
    );
    let idx = meta::pset_index(&m);
    assert_eq!(meta::properties_json(&m, &idx, 10), r#"{"S":{"P":2}}"#);
    let r = RecordBuilder::new(&m, NeededFields::all()).record(&m.get(10).unwrap());
    assert_eq!(r.to_json(Some(&["props".into()])), r#"{"props":{"S":{"P":2}}}"#);
}

#[test]
fn type_objects_list_their_own_sets_both_ways() {
    let m = model(
        "#10=IFCWALLTYPE('4aS3BCk291UvhgP2a6eflL',$,'T1',$,$,(#30),$,$,$,.STANDARD.);
#20=IFCPROPERTYSINGLEVALUE('P',$,IFCINTEGER(1),$);
#30=IFCPROPERTYSET('0aS3BCk291UvhgP2a6eflL',$,'S',$,(#20));",
    );
    let r = RecordBuilder::new(&m, NeededFields::all()).record(&m.get(10).unwrap());
    assert_eq!(r.to_json(Some(&["props".into()])), r#"{"props":{"S":{"P":1}}}"#);
    assert_eq!(meta::properties_json(&m, &meta::pset_index(&m), 10), r#"{"S":{"P":1}}"#);
}
