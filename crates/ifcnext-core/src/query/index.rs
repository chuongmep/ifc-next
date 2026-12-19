//! [`Index`]: the relationships of a model, and the [`Record`]s built from them.

use super::record::{Record, Val, FIELDS};
use crate::attr::{self, RelSpec};
use crate::pset::PropValue;
use crate::{Entity, FxMap, Model, Value};
use rayon::prelude::*;

/// Which relationship indices a query needs.
#[derive(Clone, Copy, Debug, Default)]
pub struct Need {
    /// The object's own attributes (guid, name, description, ...).
    pub attrs: bool,
    /// Property sets and quantities (`Pset.Property` fields).
    pub props: bool,
    /// Spatial containment and aggregation (`storey`, `container`).
    pub spatial: bool,
    /// Type objects (`type_name`).
    pub types: bool,
    /// Material associations (`material`).
    pub material: bool,
}

impl Need {
    /// Every index.
    pub fn all() -> Need {
        Need { attrs: true, props: true, spatial: true, types: true, material: true }
    }
    /// From the fields a query touches (`None` = full records).
    pub fn for_fields<'a>(fields: Option<impl IntoIterator<Item = &'a str>>) -> Need {
        let Some(fields) = fields else { return Need::all() };
        let mut n = Need::default();
        for f in fields {
            // built-in field names are case-insensitive, like [`Record::get`]
            match f.to_ascii_lowercase().as_str() {
                "storey" | "container" => n.spatial = true,
                "type_name" => n.types = true,
                "material" => n.material = true,
                "props" => n.props = true,
                f if f.contains('.') => n.props = true,
                "id" | "type" => {}
                _ => n.attrs = true,
            }
        }
        n
    }
}

/// Relationship indices over a model, built once per query.
pub struct Index<'m> {
    m: &'m Model,
    need: Need,
    psets: FxMap<u64, Vec<u64>>,
    parent: FxMap<u64, u64>,
    contained: FxMap<u64, u64>,
    types: FxMap<u64, u64>,
    material: FxMap<u64, u64>,
}

/// `(child, parent)` pairs of every relationship of type `rel.ty`.
fn rel_pairs(m: &Model, rel: RelSpec) -> Vec<(u64, u64)> {
    m.by_type(rel.ty)
        .collect::<Vec<_>>()
        .par_iter()
        .flat_map_iter(|e| {
            let a = e.args().unwrap_or_default();
            let t = a.get(rel.parent).and_then(|v| v.as_ref());
            let o = a.get(rel.children).map(|v| v.as_refs()).unwrap_or_default();
            o.into_iter().filter_map(move |o| Some((o, t?)))
        })
        .collect()
}

/// Maximum number of containment / decomposition steps walked up from an
/// object to find its storey.
const MAX_SPATIAL_DEPTH: usize = 64;

impl<'m> Index<'m> {
    /// Build the indices that `need` asks for.
    pub fn new(m: &'m Model, need: Need) -> Index<'m> {
        let mut ix = Index { m, need, psets: FxMap::default(), parent: FxMap::default(), contained: FxMap::default(), types: FxMap::default(), material: FxMap::default() };
        if need.props {
            ix.psets = crate::meta::pset_index(m);
        }
        if need.spatial {
            for rel in attr::SPATIAL_RELS {
                let map = if rel.ty == attr::CONTAINED.ty { &mut ix.contained } else { &mut ix.parent };
                map.extend(rel_pairs(m, rel));
            }
        }
        if need.types {
            ix.types.extend(rel_pairs(m, attr::DEFINES_BY_TYPE));
        }
        if need.material {
            ix.material.extend(rel_pairs(m, attr::ASSOCIATES_MATERIAL));
        }
        ix
    }

    pub(super) fn name_of(&self, id: u64) -> Option<String> {
        self.m.args(id).ok()?.get(attr::NAME)?.as_str().map(|s| s.into_owned())
    }

    /// Nearest spatial container and the storey above it.
    pub(super) fn spatial(&self, id: u64) -> (Option<u64>, Option<u64>) {
        let mut cur = id;
        let mut container = None;
        for _ in 0..MAX_SPATIAL_DEPTH {
            let next = self.contained.get(&cur).or_else(|| self.parent.get(&cur)).copied();
            let Some(n) = next else { break };
            if container.is_none() && self.contained.contains_key(&cur) {
                container = Some(n);
            }
            if self.m.type_of(n) == Some("IFCBUILDINGSTOREY") {
                return (container.or(Some(n)), Some(n));
            }
            cur = n;
        }
        (container, None)
    }

    /// Record for one object (no check that it *is* an object).
    pub fn record(&self, e: &Entity) -> Record {
        // skip decoding when only id / type and relationships are needed
        let a = if self.need.attrs { e.args().unwrap_or_default() } else { Vec::new() };
        let st = |i: usize| a.get(i).and_then(|v| v.as_str()).map(|s| Val::Str(s.into_owned())).unwrap_or(Val::Null);
        let id = e.id();
        let mut fields: Vec<(&'static str, Val)> = Vec::with_capacity(FIELDS.len());
        fields.push(("id", Val::Num(id as f64)));
        fields.push(("type", Val::Str(e.type_name().to_string())));
        fields.push(("guid", st(attr::GLOBAL_ID)));
        fields.push(("name", st(attr::NAME)));
        fields.push(("description", st(attr::DESCRIPTION)));
        fields.push(("object_type", st(attr::OBJECT_TYPE)));
        // Tag: decided by the entity type. IfcElement attribute 7 (after
        // ObjectPlacement / Representation) and IfcTypeProduct attribute 7
        // (after HasPropertySets / RepresentationMaps); spatial elements have
        // LongName there instead, IfcProxy has Tag at 8, processes, controls,
        // resources, actors, groups and process / resource types have none.
        let tag = match e.type_name() {
            t if is_spatial(t) || is_non_product(t) => Val::Null,
            "IFCPROXY" => st(attr::PROXY_TAG),
            t if is_type_object(t) => if is_type_product(t) { st(attr::TAG) } else { Val::Null },
            // other products: attribute 5 must look like an ObjectPlacement
            _ if matches!(a.get(attr::OBJECT_PLACEMENT), Some(Value::Ref(_)) | Some(Value::Null)) => st(attr::TAG),
            _ => Val::Null,
        };
        fields.push(("tag", tag));
        if self.need.spatial {
            let (c, s) = self.spatial(id);
            fields.push(("storey", s.and_then(|s| self.name_of(s)).map(Val::Str).unwrap_or(Val::Null)));
            fields.push(("container", c.and_then(|c| self.name_of(c)).map(Val::Str).unwrap_or(Val::Null)));
        }
        if self.need.types {
            fields.push(("type_name", self.types.get(&id).and_then(|&t| self.name_of(t)).map(Val::Str).unwrap_or(Val::Null)));
        }
        if self.need.material {
            let names = self.material.get(&id).map(|&mt| crate::common::material_names(self.m, mt)).unwrap_or_default();
            fields.push(("material", if names.is_empty() { Val::Null } else { Val::Str(names.join(" / ")) }));
        }
        let mut props = Vec::new();
        if self.need.props {
            // a type object's own sets are its HasPropertySets (they are not
            // attached by IfcRelDefinesByProperties)
            let own;
            let ids = match self.psets.get(&id) {
                Some(v) => v.as_slice(),
                None if is_type_object(e.type_name()) => {
                    own = a.get(attr::TYPE_PSETS).map(|v| v.as_refs()).or_else(|| e.args().ok().and_then(|x| x.get(attr::TYPE_PSETS).map(|v| v.as_refs()))).unwrap_or_default();
                    own.as_slice()
                }
                None => &[],
            };
            let sets = crate::pset::merged(self.m, ids, prop_val);
            for (set, ps) in sets {
                props.extend(ps.into_iter().map(|(k, v)| (set.clone(), k, v)));
            }
        }
        Record { id, fields, props }
    }
}

/// Subtypes of IfcSpatialElement (IFC2X3 to IFC4X3): their attribute 7 is
/// LongName, not Tag.
pub(super) fn is_spatial(upper: &str) -> bool {
    matches!(
        upper,
        "IFCSITE"
            | "IFCBUILDING"
            | "IFCBUILDINGSTOREY"
            | "IFCSPACE"
            | "IFCSPATIALZONE"
            | "IFCEXTERNALSPATIALELEMENT"
            | "IFCSPATIALELEMENT"
            | "IFCSPATIALSTRUCTUREELEMENT"
            | "IFCFACILITY"
            | "IFCFACILITYPART"
            | "IFCFACILITYPARTCOMMON"
            | "IFCBRIDGE"
            | "IFCBRIDGEPART"
            | "IFCROAD"
            | "IFCROADPART"
            | "IFCRAILWAY"
            | "IFCRAILWAYPART"
            | "IFCTUNNEL"
            | "IFCTUNNELPART"
            | "IFCMARINEFACILITY"
            | "IFCMARINEPART"
    )
}

/// Type objects (IfcTypeObject and its subtypes): `*TYPE` entities and the
/// IFC2X3 door and window styles.
pub(super) fn is_type_object(upper: &str) -> bool {
    matches!(upper, "IFCDOORSTYLE" | "IFCWINDOWSTYLE" | "IFCTYPEOBJECT") || (upper.starts_with("IFC") && upper.ends_with("TYPE"))
}

/// Subtypes of IfcTypeProduct (IFC2X3 to IFC4X3), whose attribute 7 is Tag:
/// every `*TYPE` entity but IfcTypeObject itself and the process and
/// resource types (IFC4: Identification, LongDescription at 6 and 7), plus
/// the IFC2X3 door and window styles.
fn is_type_product(upper: &str) -> bool {
    match upper {
        "IFCDOORSTYLE" | "IFCWINDOWSTYLE" => true,
        "IFCTYPEOBJECT" | "IFCTYPEPROCESS" | "IFCTYPERESOURCE" => false,
        t if t.ends_with("RESOURCETYPE") => false,
        "IFCTASKTYPE" | "IFCPROCEDURETYPE" | "IFCEVENTTYPE" => false,
        t => t.starts_with("IFC") && t.ends_with("TYPE"),
    }
}

/// IfcObject subtypes that are not products (IFC2X3 to IFC4X3): processes,
/// controls, resources, actors and groups, and the contexts. They have no
/// Tag, and their attribute 5 (Identification, ...) may be `$` like an unset
/// ObjectPlacement.
pub(super) fn is_non_product(upper: &str) -> bool {
    matches!(
        upper,
        // IfcProcess
        "IFCPROCESS"
            | "IFCTASK"
            | "IFCPROCEDURE"
            | "IFCEVENT"
            | "IFCMOVE"
            | "IFCORDERACTION"
            // IfcControl
            | "IFCCONTROL"
            | "IFCACTIONREQUEST"
            | "IFCCONDITIONCRITERION"
            | "IFCCOSTITEM"
            | "IFCCOSTSCHEDULE"
            | "IFCEQUIPMENTSTANDARD"
            | "IFCFURNITURESTANDARD"
            | "IFCPERFORMANCEHISTORY"
            | "IFCPERMIT"
            | "IFCPROJECTORDER"
            | "IFCPROJECTORDERRECORD"
            | "IFCSCHEDULETIMECONTROL"
            | "IFCSERVICELIFE"
            | "IFCSPACEPROGRAM"
            | "IFCTIMESERIESSCHEDULE"
            | "IFCWORKCALENDAR"
            | "IFCWORKCONTROL"
            | "IFCWORKPLAN"
            | "IFCWORKSCHEDULE"
            // IfcResource
            | "IFCRESOURCE"
            | "IFCCONSTRUCTIONRESOURCE"
            | "IFCCREWRESOURCE"
            | "IFCLABORRESOURCE"
            | "IFCSUBCONTRACTRESOURCE"
            | "IFCCONSTRUCTIONEQUIPMENTRESOURCE"
            | "IFCCONSTRUCTIONMATERIALRESOURCE"
            | "IFCCONSTRUCTIONPRODUCTRESOURCE"
            // IfcActor
            | "IFCACTOR"
            | "IFCOCCUPANT"
            // IfcGroup
            | "IFCGROUP"
            | "IFCSYSTEM"
            | "IFCZONE"
            | "IFCBUILDINGSYSTEM"
            | "IFCBUILTSYSTEM"
            | "IFCDISTRIBUTIONSYSTEM"
            | "IFCDISTRIBUTIONCIRCUIT"
            | "IFCELECTRICALCIRCUIT"
            | "IFCSTRUCTURALANALYSISMODEL"
            | "IFCSTRUCTURALLOADGROUP"
            | "IFCSTRUCTURALLOADCASE"
            | "IFCSTRUCTURALRESULTGROUP"
            | "IFCINVENTORY"
            | "IFCASSET"
            | "IFCCONDITION"
            // IfcContext
            | "IFCPROJECT"
            | "IFCPROJECTLIBRARY"
    )
}

/// A property value as a field value (see [`crate::pset`] for the rules).
fn prop_val(v: PropValue<'_>) -> Val {
    match v {
        PropValue::One(v) => Val::from_value(&v),
        PropValue::Bounded { upper, lower } => Val::Json(format!(
            r#"{{"upper":{},"lower":{}}}"#,
            upper.map(|v| Val::from_value(&v).to_json()).unwrap_or("null".into()),
            lower.map(|v| Val::from_value(&v).to_json()).unwrap_or("null".into())
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::tests::model;

    #[test]
    fn records_carry_spatial_type_material_and_props() {
        let m = model();
        let ix = Index::new(&m, Need::all());
        let r = ix.record(&m.get(10).unwrap());
        assert_eq!(r.get("name"), Some(&Val::Str("W1".into())));
        assert_eq!(r.get("tag"), Some(&Val::Str("T-10".into())));
        assert_eq!(r.get("storey"), Some(&Val::Str("Level 1".into())));
        assert_eq!(r.get("container"), Some(&Val::Str("Level 1".into())));
        assert_eq!(r.get("type_name"), Some(&Val::Str("Basic 200".into())));
        assert_eq!(r.get("material"), Some(&Val::Str("Concrete / Plaster".into())));
        assert_eq!(r.get("Pset_WallCommon.IsExternal"), Some(&Val::Bool(true)));
        assert_eq!(r.get("pset_wallcommon.firerating"), Some(&Val::Str("EI30".into())));
        assert_eq!(r.get("Qto_WallBaseQuantities.NetVolume"), Some(&Val::Num(2.5)));
        let j = r.to_json(None);
        assert!(j.contains(r#""props":{"Pset_WallCommon":{"IsExternal":true,"FireRating":"EI30"},"Qto_WallBaseQuantities":{"Width":200,"NetVolume":2.5}}"#), "{j}");
        let j = r.to_json(Some(&["id".into(), "storey".into(), "Pset_WallCommon.FireRating".into(), "nope".into()]));
        assert_eq!(j, r#"{"id":10,"storey":"Level 1","Pset_WallCommon.FireRating":"EI30","nope":null}"#);
    }

    #[test]
    fn type_objects_carry_their_own_property_sets() {
        let data = "#1=IFCPROPERTYSINGLEVALUE('Type Mark',$,IFCLABEL('W-200'),$);\n#2=IFCPROPERTYSET('0aS3BCk291UvhgP2a6eflL',$,'Identity Data',$,(#1));\n\
#3=IFCWALLTYPE('1aS3BCk291UvhgP2a6eflL',$,'Basic 200',$,$,(#2),$,$,$,.STANDARD.);\n#4=IFCWALLTYPE('2aS3BCk291UvhgP2a6eflL',$,'Bare',$,$,$,$,$,$,.STANDARD.);\n\
#5=IFCWALL('3aS3BCk291UvhgP2a6eflL',$,'W1',$,$,$,$,$,$);\n#6=IFCRELDEFINESBYTYPE('4aS3BCk291UvhgP2a6eflL',$,$,$,(#5),#3);\n";
        let f = format!("ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC4'));ENDSEC;\nDATA;\n{data}ENDSEC;\nEND-ISO-10303-21;\n");
        let m = Model::from_bytes(f.into_bytes()).unwrap();
        // with attributes decoded and without (props only)
        for need in [Need::all(), Need { props: true, ..Need::default() }] {
            let ix = Index::new(&m, need);
            assert_eq!(ix.record(&m.get(3).unwrap()).get("Identity Data.Type Mark"), Some(&Val::Str("W-200".into())));
            assert_eq!(ix.record(&m.get(5).unwrap()).get("Identity Data.Type Mark"), Some(&Val::Str("W-200".into())), "inherited by the occurrence");
            assert!(ix.record(&m.get(4).unwrap()).props.is_empty());
        }
    }
}
