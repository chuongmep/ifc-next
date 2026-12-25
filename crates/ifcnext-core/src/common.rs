//! Small helpers shared by the geometry kernel, the query engine and the
//! `ifcnext-ops` / `ifcnext-edit` crates, so that each exists exactly once:
//!
//! * [`entity_json`]: an entity as the `{"id","type","args"}` record of the
//!   `get` / `entities` operations, the editor and `ifcnext query --json`;
//! * [`material_ids`] / [`material_names`]: the `IfcMaterial`s behind a
//!   material selection (layer sets, profile sets, constituent sets, lists
//!   and their usages), used for colours (geometry) and the `material`
//!   record field (queries);
//! * [`is_product_shape`]: the types that hold the representations of a product;
//! * [`csv_cell`]: the quoting of a CSV field, for every table written as CSV.

use crate::meta::{json_str, value_json};
use crate::{attr, Model, Value};
use std::borrow::Cow;

/// A CSV field (RFC 4180): quoted when it holds a comma, a quote or a line break.
pub fn csv_cell(s: &str) -> Cow<'_, str> {
    if s.contains([',', '"', '\n', '\r']) {
        Cow::Owned(format!("\"{}\"", s.replace('"', "\"\"")))
    } else {
        Cow::Borrowed(s)
    }
}

/// Whether an entity of type `ty` holds the representations of a product.
/// IFC2X3 also allows the supertype itself (AutoCAD Architecture 2010).
pub fn is_product_shape(ty: &str) -> bool {
    matches!(ty, "IFCPRODUCTDEFINITIONSHAPE" | "IFCPRODUCTREPRESENTATION")
}

/// One entity as a JSON record: `{"id":1,"type":"IFCWALL","args":[...]}`
/// (references are `"#12"` strings, see [`crate::meta::value_json`]).
pub fn entity_json(id: u64, type_name: &str, args: &[Value]) -> String {
    let mut s = format!("{{\"id\":{id},\"type\":{},\"args\":[", json_str(type_name));
    for (i, a) in args.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&value_json(a));
    }
    s.push_str("]}");
    s
}

/// The `IfcMaterial` ids reached from a material selection `id` (an
/// `IfcMaterial`, a layer / profile / constituent set or its usage, a
/// material list, a layer, profile or constituent), in file order, each
/// material once (at its first occurrence).
///
/// Every slot accepts a single reference or a list, the `*WithOffsets`
/// subtypes are followed, and the walk follows chains of at most 6
/// references from `id` (7 levels, `id` included). Each entity is visited
/// at most once, so self-referencing or shared selections stay linear.
pub fn material_ids(m: &Model, id: u64) -> Vec<u64> {
    let mut out = Vec::new();
    let mut seen = crate::FxSet::default();
    walk(m, id, 0, &mut seen, &mut out);
    out
}

/// Names of [`material_ids`] (materials without a name are skipped).
pub fn material_names(m: &Model, id: u64) -> Vec<String> {
    material_ids(m, id)
        .into_iter()
        .filter_map(|mid| attr::text(&m.get(mid)?.args().ok()?, attr::MATERIAL_NAME))
        .collect()
}

/// Deepest reference chain followed by [`material_ids`].
const MAX_MATERIAL_DEPTH: usize = 6;

fn walk(m: &Model, id: u64, depth: usize, seen: &mut crate::FxSet<u64>, out: &mut Vec<u64>) {
    if depth > MAX_MATERIAL_DEPTH || !seen.insert(id) {
        return;
    }
    let Some(e) = m.get(id) else { return };
    let ty = e.type_name();
    if ty == "IFCMATERIAL" {
        out.push(id);
        return;
    }
    // argument holding the next level (a reference or a list of them)
    let at = match ty {
        "IFCMATERIALLAYERSETUSAGE" | "IFCMATERIALPROFILESETUSAGE" | "IFCMATERIALPROFILESETUSAGETAPERING" => attr::MATERIAL_USAGE_SET,
        "IFCMATERIALLAYERSET" | "IFCMATERIALLIST" => attr::MATERIAL_LAYERS,
        "IFCMATERIALLAYER" | "IFCMATERIALLAYERWITHOFFSETS" => attr::MATERIAL_LAYER_MATERIAL,
        "IFCMATERIALPROFILESET" | "IFCMATERIALCONSTITUENTSET" => attr::MATERIAL_SET_ITEMS,
        "IFCMATERIALPROFILE" | "IFCMATERIALPROFILEWITHOFFSETS" | "IFCMATERIALCONSTITUENT" => attr::MATERIAL_PART_MATERIAL,
        _ => return,
    };
    let Ok(a) = e.args() else { return };
    let Some(v) = a.get(at) else { return };
    for r in v.as_refs().into_iter().chain(v.as_ref()) {
        walk(m, r, depth + 1, seen, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC4'));ENDSEC;\nDATA;\n\
#1=IFCMATERIAL('Brick',$,$);\n\
#2=IFCMATERIAL('Concrete',$,$);\n\
#3=IFCMATERIALLAYER(#1,0.1,$,$,$,$,$);\n\
#4=IFCMATERIALLAYERWITHOFFSETS(#2,0.2,$,$,$,$,$,.AXIS2.,(0.,0.));\n\
#5=IFCMATERIALLAYERSET((#3,#4),'Wall',$);\n\
#6=IFCMATERIALLAYERSETUSAGE(#5,.AXIS2.,.POSITIVE.,0.,$);\n\
#7=IFCMATERIALCONSTITUENT('Frame',$,#1,$,$);\n\
#8=IFCMATERIALCONSTITUENTSET('Door',$,(#7));\n\
#9=IFCMATERIALPROFILEWITHOFFSETS('P',$,#2,$,0,$,(0.));\n\
#10=IFCMATERIALPROFILESET('PS',$,(#9),$);\n\
#11=IFCMATERIALLIST((#2,#1));\n\
#12=IFCMATERIAL($,$,$);\n\
#13=IFCMATERIALLIST((#12));\n\
ENDSEC;\nEND-ISO-10303-21;\n";

    #[test]
    fn material_walk() {
        let m = Model::from_bytes(FILE.as_bytes().to_vec()).unwrap();
        assert_eq!(material_ids(&m, 1), [1]);
        assert_eq!(material_names(&m, 6), ["Brick", "Concrete"], "layer set usage, incl. a layer with offsets");
        assert_eq!(material_names(&m, 8), ["Brick"]);
        assert_eq!(material_names(&m, 10), ["Concrete"], "profile with offsets");
        assert_eq!(material_names(&m, 11), ["Concrete", "Brick"]);
        assert_eq!(material_ids(&m, 13), [12]);
        assert!(material_names(&m, 13).is_empty(), "unnamed materials have no name");
        assert!(material_ids(&m, 999).is_empty());
    }

    #[test]
    fn material_walk_self_reference_is_linear_and_deduped() {
        // a list holding itself 40 times and a cycle through a second list
        let refs = vec!["#20"; 40].join(",");
        let f = FILE.replace("ENDSEC;\nEND", &format!("#20=IFCMATERIALLIST((#1,{refs},#21,#2));\n#21=IFCMATERIALLIST((#20,#2,#1,#21));\nENDSEC;\nEND"));
        let m = Model::from_bytes(f.into_bytes()).unwrap();
        let t = std::time::Instant::now();
        for _ in 0..1000 {
            assert_eq!(material_ids(&m, 20), [1, 2]);
            assert_eq!(material_names(&m, 21), ["Brick", "Concrete"]);
        }
        assert!(t.elapsed().as_secs() < 1, "{:?}", t.elapsed());
        // the same material in two layers is reported once
        let f = FILE.replace("ENDSEC;\nEND", "#30=IFCMATERIALLAYER(#1,0.1,$,$,$,$,$);\n#31=IFCMATERIALLAYERSET((#3,#30),'W2',$);\nENDSEC;\nEND");
        let m = Model::from_bytes(f.into_bytes()).unwrap();
        assert_eq!(material_names(&m, 31), ["Brick"]);
    }

    #[test]
    fn entity_records() {
        let m = Model::from_bytes(FILE.as_bytes().to_vec()).unwrap();
        let e = m.get(3).unwrap();
        assert_eq!(entity_json(e.id(), e.type_name(), &e.args().unwrap()), r##"{"id":3,"type":"IFCMATERIALLAYER","args":["#1",0.1,null,null,null,null,null]}"##);
    }
}
