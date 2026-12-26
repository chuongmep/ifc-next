//! [`Model::without_geometry`]: the same model, a tenth of the bytes.

use super::Model;
use crate::step;

/// Types that only describe shapes, placements and how they look: the start of
/// their names. Nothing else is told by them but geometry.
const GEOMETRY: &[&str] = &[
    "IFCADVANCED", "IFCAXIS1", "IFCAXIS2", "IFCBLOCK", "IFCBOOLEAN", "IFCBOUNDINGBOX", "IFCBOXEDHALFSPACE", "IFCBSPLINE", "IFCCARTESIANPOINT", "IFCCARTESIANTRANSFORMATION",
    "IFCCIRCLE", "IFCCLOSEDSHELL", "IFCCOLOURRGB", "IFCCOMPOSITECURVE", "IFCCONNECTEDFACESET", "IFCCSG", "IFCCURVESTYLE", "IFCCYLINDRICALSURFACE", "IFCDIRECTION", "IFCEDGE",
    "IFCELLIPSE", "IFCEXTRUDEDAREASOLID", "IFCFACE", "IFCFILLAREASTYLE", "IFCFIXEDREFERENCESWEPT", "IFCGEOMETRICCURVESET", "IFCGEOMETRICSET", "IFCHALFSPACE", "IFCINDEXED",
    "IFCINTERSECTIONCURVE", "IFCLINE", "IFCLOCALPLACEMENT", "IFCMANIFOLDSOLIDBREP", "IFCMAPPEDITEM", "IFCOFFSETCURVE", "IFCOPENSHELL", "IFCORIENTEDEDGE", "IFCPCURVE", "IFCPLANE",
    "IFCPOINTON", "IFCPOLYGONALBOUNDEDHALFSPACE", "IFCPOLYGONALFACESET", "IFCPOLYLINE", "IFCPOLYLOOP", "IFCPRESENTATIONSTYLE", "IFCPRODUCTDEFINITIONSHAPE", "IFCPRODUCTREPRESENTATION", "IFCRATIONALBSPLINE",
    "IFCREPRESENTATIONMAP", "IFCREVOLVEDAREASOLID", "IFCSEAMCURVE", "IFCSECTIONEDS", "IFCSHAPEREPRESENTATION", "IFCSHELLBASED", "IFCSPHERICALSURFACE", "IFCSTYLEDITEM",
    "IFCSTYLEDREPRESENTATION", "IFCSUBEDGE", "IFCSURFACECURVE", "IFCSURFACEOF", "IFCSURFACESTYLE", "IFCSWEPTDISK", "IFCTEXTURE", "IFCTOROIDALSURFACE", "IFCTRIANGULATED", "IFCTRIMMEDCURVE",
    "IFCVECTOR", "IFCVERTEX",
];

impl Model {
    /// The types [`Model::without_geometry`] leaves out.
    pub fn geometry_types(&self) -> Vec<&str> {
        // an object (GlobalId first) stays, whatever its name starts with: IfcLinearElement
        let rooted = |ty: &str| self.by_type(ty).next().is_some_and(|e| matches!(e.args().as_deref(), Ok([step::Value::Str(g), ..]) if g.len() == 22));
        self.type_names().iter().map(String::as_str).filter(|t| GEOMETRY.iter().any(|g| t.starts_with(g)) && !rooted(t)).collect()
    }

    /// An IFC file with every entity of this one but its geometry, numbered as
    /// here: objects, relationships, property sets, types, materials and units
    /// read the same from it. References to what is left out stay, and lead
    /// nowhere: it is for reading data, not a model to hand on.
    pub fn without_geometry(&self) -> Vec<u8> {
        let left_out: Vec<&str> = self.geometry_types();
        let mut kept: Vec<std::ops::Range<usize>> =
            self.type_names().iter().filter(|t| !left_out.contains(&t.as_str())).flat_map(|t| self.by_type(t).map(|e| e.span())).collect();
        kept.sort_unstable_by_key(|s| s.start);
        let start = step::parse_header(&self.buf).map_or(0, |(_, data)| data);
        let mut out = Vec::with_capacity(start + kept.iter().map(|s| s.len() + 1).sum::<usize>() + 64);
        out.extend_from_slice(&self.buf[..start]);
        out.push(b'\n');
        for s in kept {
            out.extend_from_slice(&self.buf[s]);
            out.push(b'\n');
        }
        out.extend_from_slice(b"ENDSEC;\n");
        if self.is_complete() {
            out.extend_from_slice(b"END-ISO-10303-21;\n");
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::{Query, RecordBuilder, NeededFields};

    #[test]
    fn the_data_reads_the_same_without_geometry() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests");
        let mut read = 0;
        for folder in ["data", "fixtures", "fixtures/upstream"] {
            for f in std::fs::read_dir(format!("{dir}/{folder}")).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "ifc")) {
                let Ok(m) = Model::open(f.path()) else { continue };
                let light = Model::from_bytes(m.without_geometry()).unwrap();
                let what = f.path().display().to_string();
                assert_eq!((light.schema(), light.is_complete()), (m.schema(), m.is_complete()), "{what}");
                let all = |m: &Model| {
                    let mut out = vec![];
                    Query::default().run(m, |r| {
                        out.push(format!("{r:?}"));
                        true
                    }).unwrap();
                    out
                };
                assert_eq!(all(&light), all(&m), "{what}");
                let (sets, light_sets) = (crate::meta::pset_index(&m), crate::meta::pset_index(&light));
                let ix = RecordBuilder::new(&m, NeededFields::default());
                for t in crate::query::object_types(&m) {
                    for e in m.by_type(&t) {
                        assert_eq!(light.get(e.id()).map(|e| e.to_step()), Some(e.to_step()), "{what}");
                        assert_eq!(crate::meta::properties_json(&light, &light_sets, e.id()), crate::meta::properties_json(&m, &sets, e.id()), "{what} #{}", e.id());
                        let _ = ix.record(&e);
                    }
                }
                for t in m.geometry_types() {
                    assert_eq!(light.count_of(t), 0);
                }
                read += 1;
            }
        }
        assert!(read > 15, "{read}");
    }

    #[test]
    fn an_object_named_like_geometry_stays() {
        let m = Model::from_bytes(super::super::tests::file("#1=IFCSURFACESTYLE('x',.BOTH.,());\n#2=IFCLINEARELEMENT('0aS3BCk291UvhgP2a6eflL',$,'L',$,$,$,$);\n#3=IFCLINE(#4,#5);")).unwrap();
        let light = Model::from_bytes(m.without_geometry()).unwrap();
        assert_eq!(light.iter().map(|e| e.id()).collect::<Vec<_>>(), [2]);
    }
}
