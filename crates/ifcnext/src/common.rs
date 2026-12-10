//! Small helpers shared by the geometry kernel, the query engine and the
//! `ifcnext-ops` / `ifcnext-edit` crates, so that each exists exactly once:
//!
//! * [`entity_json`]: an entity as the `{"id","type","args"}` record of the
//!   `get` / `entities` operations, the editor and `ifcnext query --json`;
//! * [`material_ids`] / [`material_names`]: the `IfcMaterial`s behind a
//!   material selection (layer sets, profile sets, constituent sets, lists
//!   and their usages), used for colours (geometry) and the `material`
//!   record field (queries).

use crate::meta::{json_str, value_json};
use crate::{attr, Model, Value};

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
/// material list, a layer, profile or constituent), in file order.
///
/// Every slot accepts a single reference or a list, the `*WithOffsets`
/// subtypes are followed, and the walk follows chains of at most 6
/// references from `id` (7 levels, `id` included).
pub fn material_ids(m: &Model, id: u64) -> Vec<u64> {
    let mut out = Vec::new();
    walk(m, id, 0, &mut out);
    out
}

/// Names of [`material_ids`] (materials without a name are skipped).
pub fn material_names(m: &Model, id: u64) -> Vec<String> {
    material_ids(m, id)
        .into_iter()
        .filter_map(|mid| m.get(mid)?.args().ok()?.get(attr::MATERIAL_NAME).and_then(|v| v.as_str()).map(|s| s.into_owned()))
        .collect()
}

/// Deepest reference chain followed by [`material_ids`].
const MAX_MATERIAL_DEPTH: usize = 6;

fn walk(m: &Model, id: u64, depth: usize, out: &mut Vec<u64>) {
    if depth > MAX_MATERIAL_DEPTH {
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
        walk(m, r, depth + 1, out);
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
    fn entity_records() {
        let m = Model::from_bytes(FILE.as_bytes().to_vec()).unwrap();
        let e = m.get(3).unwrap();
        assert_eq!(entity_json(e.id(), e.type_name(), &e.args().unwrap()), r##"{"id":3,"type":"IFCMATERIALLAYER","args":["#1",0.1,null,null,null,null,null]}"##);
    }
}
