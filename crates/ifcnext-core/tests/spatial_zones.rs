//! Spatial zones (fire compartments and the like): their place in the tree, and that they
//! are not drawn as solids.

use ifcnext_core::geom::{Kernel, Settings};
use ifcnext_core::query::{FieldValue, Query};
use ifcnext_core::Model;

/// Two storeys with a wall and a zone in the first; `refs` are the references.
fn model(refs: &str) -> Model {
    let text = format!(
        "ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
        #1=IFCPROJECT('0aS3BCk291UvhgP2a6eflL',$,'P',$,$,$,$,$,$);\n\
        #2=IFCBUILDINGSTOREY('1aS3BCk291UvhgP2a6eflL',$,'L1',$,$,$,$,$,$,0.);\n\
        #3=IFCBUILDINGSTOREY('2aS3BCk291UvhgP2a6eflL',$,'L2',$,$,$,$,$,$,3.);\n\
        #4=IFCRELAGGREGATES('3aS3BCk291UvhgP2a6eflL',$,$,$,#1,(#2,#3));\n\
        #10=IFCCARTESIANPOINT((0.,0.,0.));\n\
        #11=IFCAXIS2PLACEMENT3D(#10,$,$);\n\
        #12=IFCBLOCK(#11,4.,4.,3.);\n\
        #13=IFCSHAPEREPRESENTATION($,'Body','CSG',(#12));\n\
        #14=IFCPRODUCTDEFINITIONSHAPE($,$,(#13));\n\
        #20=IFCWALL('0bS3BCk291UvhgP2a6eflL',$,'W',$,$,$,#14,$,$);\n\
        #21=IFCRELCONTAINEDINSPATIALSTRUCTURE('1bS3BCk291UvhgP2a6eflL',$,$,$,(#20),#2);\n\
        #30=IFCSPATIALZONE('2bS3BCk291UvhgP2a6eflL',$,'Zone1',$,$,$,#14,$,.FIRESAFETY.);\n\
        #31=IFCGROUP('3bS3BCk291UvhgP2a6eflL',$,'G',$,$);\n\
        {refs}ENDSEC;\nEND-ISO-10303-21;\n"
    );
    Model::from_bytes(text.into_bytes()).unwrap()
}

/// The names under each node of the tree, as `P(L1(W) L2)`.
fn tree(m: &Model) -> String {
    fn show(n: &ifcnext_core::meta::Node) -> String {
        let kids: Vec<String> = n.children.iter().map(show).collect();
        if kids.is_empty() { n.name.clone() } else { format!("{}({})", n.name, kids.join(" ")) }
    }
    m.tree().iter().map(show).collect()
}

/// The storey of an object, which is its container here as well.
fn storey(m: &Model, id: u64) -> Option<String> {
    let mut found = None;
    let query = Query { select: Some(vec!["storey".into(), "container".into()]), ..Query::default() };
    query
        .run(m, |r| {
            if r.id == id {
                assert_eq!(r.get("storey"), r.get("container"));
                found = r.get("storey").filter(|v| **v != FieldValue::Null).map(FieldValue::to_text);
            }
            true
        })
        .unwrap();
    found
}

#[test]
fn a_referenced_zone_is_in_the_tree_and_has_a_storey() {
    // the zone goes through both storeys: it is shown once, in the first that refers to it.
    // The wall of L1 also passes L2 and stays in L1; a group is in no place
    let m = model(
        "#40=IFCRELREFERENCEDINSPATIALSTRUCTURE('0cS3BCk291UvhgP2a6eflL',$,$,$,(#30,#31),#2);\n\
         #41=IFCRELREFERENCEDINSPATIALSTRUCTURE('1cS3BCk291UvhgP2a6eflL',$,$,$,(#30,#20),#3);\n",
    );
    assert_eq!(tree(&m), "P(L1(W Zone1) L2)");
    assert_eq!(storey(&m, 30).as_deref(), Some("L1"));
    assert_eq!(storey(&m, 20).as_deref(), Some("L1"));
}

#[test]
fn a_zone_with_a_place_stays_there_and_loops_end() {
    let m = model(
        "#40=IFCRELAGGREGATES('0cS3BCk291UvhgP2a6eflL',$,$,$,#3,(#30));\n\
         #41=IFCRELREFERENCEDINSPATIALSTRUCTURE('1cS3BCk291UvhgP2a6eflL',$,$,$,(#30),#2);\n\
         #42=IFCRELREFERENCEDINSPATIALSTRUCTURE('2cS3BCk291UvhgP2a6eflL',$,$,$,(#1,#30),#30);\n",
    );
    assert_eq!(tree(&m), "P(L1(W) L2(Zone1))");
    assert_eq!(storey(&m, 30).as_deref(), Some("L2"));
}

#[test]
fn a_zone_is_drawn_only_when_asked_for() {
    let m = model("");
    assert_eq!(Kernel::new(&m, Settings::default()).products(), [20]);
    let zones = Kernel::new(&m, Settings { include: vec!["IfcSpatialZone".into()], ..Settings::default() });
    assert_eq!(zones.products(), [30]);
    // see-through, as a space
    let shape = zones.shape(30).unwrap().unwrap();
    assert!(shape.parts.iter().all(|p| p.color.is_none_or(|c| c[3] < 0.5)));
    assert_eq!(Kernel::new(&m, Settings { exclude: vec![], ..Settings::default() }).products().len(), 2);
}
