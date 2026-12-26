//! [`RecordBuilder`]: the relationships of a model, and the [`Record`]s built from them.

use super::record::{Record, FieldValue, CODE_SEPARATOR, FIELDS};
use crate::attr::{self, RelSpec};
use crate::pset::PropValue;
use crate::types::is_spatial;
use crate::units::{SiScale, UnitOf, Units};
use crate::{Entity, FxMap, FxSet, Model, Value};
use rayon::prelude::*;

/// Which relationship indices a query needs.
#[derive(Clone, Copy, Debug, Default)]
pub struct NeededFields {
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
    /// Classification references (`classification`).
    pub classification: bool,
}

impl NeededFields {
    /// Every index.
    pub fn all() -> NeededFields {
        NeededFields { attrs: true, props: true, spatial: true, types: true, material: true, classification: true }
    }
    /// From the fields a query touches (`None` = full records).
    pub fn for_fields<'a>(fields: Option<impl IntoIterator<Item = &'a str>>) -> NeededFields {
        let Some(fields) = fields else { return NeededFields::all() };
        let mut n = NeededFields::default();
        for f in fields {
            // built-in field names are case-insensitive, like [`Record::get`]
            match f.to_ascii_lowercase().as_str() {
                "storey" | "container" => n.spatial = true,
                "type_name" => n.types = true,
                "material" => n.material = true,
                "classification" => n.classification = true,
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
pub struct RecordBuilder<'m> {
    m: &'m Model,
    need: NeededFields,
    psets: FxMap<u64, Vec<u64>>,
    parent: FxMap<u64, u64>,
    /// The container, or the place that refers to an object without one ([`referenced_pairs`]).
    contained: FxMap<u64, u64>,
    types: FxMap<u64, u64>,
    material: FxMap<u64, u64>,
    /// An object may have a code of several systems.
    classes: FxMap<u64, Vec<u64>>,
    /// Values with a unit of their own are given in these.
    project_units: Option<Units>,
    /// The unit entities that are not the project's, each with that of the
    /// project (see [`RecordBuilder::comparable`]).
    other_units: FxMap<u64, (SiScale, SiScale)>,
}

/// The entity types a property may name as its unit.
const UNIT_TYPES: [&str; 4] = ["IFCSIUNIT", "IFCCONVERSIONBASEDUNIT", "IFCCONVERSIONBASEDUNITWITHOFFSET", "IFCDERIVEDUNIT"];

/// `(child, parent)` pairs of every relationship of type `rel.ty`.
pub(super) fn rel_pairs(m: &Model, rel: RelSpec) -> Vec<(u64, u64)> {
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

/// `(object, place)` of the objects that no storey, space or whole has, only a reference
/// (`IfcRelReferencedInSpatialStructure`), as the fire zone of a storey: the first place
/// that refers to them. An object that `placed` knows stays where it is, and so does a
/// group, which is in no place.
pub(crate) fn referenced_pairs(m: &Model, placed: impl Fn(u64) -> bool) -> Vec<(u64, u64)> {
    let mut seen = FxSet::default();
    let mut pairs = rel_pairs(m, attr::REFERENCED);
    pairs.retain(|&(o, place)| o != place && !placed(o) && !m.type_of(o).is_none_or(|t| t == "IFCPROJECT" || is_non_product(t)) && seen.insert(o));
    pairs
}

/// Maximum number of containment / decomposition steps walked up from an
/// object to find its storey.
const MAX_SPATIAL_DEPTH: usize = 64;

impl<'m> RecordBuilder<'m> {
    /// Build the indices that `need` asks for.
    pub fn new(m: &'m Model, need: NeededFields) -> RecordBuilder<'m> {
        let mut ix = RecordBuilder { m, need, psets: FxMap::default(), parent: FxMap::default(), contained: FxMap::default(), types: FxMap::default(), material: FxMap::default(), classes: FxMap::default(), project_units: None, other_units: FxMap::default() };
        if need.props {
            ix.psets = crate::meta::pset_index(m);
        }
        if need.spatial {
            for rel in attr::SPATIAL_RELS {
                let map = if rel.ty == attr::CONTAINED.ty { &mut ix.contained } else { &mut ix.parent };
                map.extend(rel_pairs(m, rel));
            }
            let referenced = referenced_pairs(m, |o| ix.contained.contains_key(&o) || ix.parent.contains_key(&o));
            ix.contained.extend(referenced);
        }
        // an object has the classification and the material of its type when it has none itself
        if need.types || need.classification || need.material {
            ix.types.extend(rel_pairs(m, attr::DEFINES_BY_TYPE));
        }
        if need.material {
            // the first one, as in rules and IDS files, when a file gives an object several
            for (object, material) in rel_pairs(m, attr::ASSOCIATES_MATERIAL) {
                ix.material.entry(object).or_insert(material);
            }
        }
        if need.classification {
            for (object, class) in rel_pairs(m, attr::ASSOCIATES_CLASSIFICATION) {
                ix.classes.entry(object).or_default().push(class);
            }
        }
        ix
    }

    /// Property values that have a unit of their own (the `Unit` attribute) in the
    /// project's unit, so that values can be compared. As the file has them otherwise.
    pub fn in_project_units(mut self, units: Units) -> RecordBuilder<'m> {
        self.project_units = Some(units);
        self
    }

    /// As [`RecordBuilder::in_project_units`], for records that people see, filter
    /// and add up: the values of one field are then all in the unit that
    /// [`crate::meta::field_units`] gives for it. A value already in the
    /// project's unit stays as the file has it.
    pub fn comparable(mut self) -> RecordBuilder<'m> {
        if self.need.props {
            let units = Units::of(self.m);
            for own in UNIT_TYPES.iter().flat_map(|t| self.m.by_type(t)).map(|e| e.id()) {
                if let Some((from, to, _)) = units.shown(self.m, own).filter(|(from, to, _)| from != to) {
                    self.other_units.insert(own, (from, to));
                }
            }
        }
        self
    }

    /// `v` in the project's unit when it has another of its own.
    fn in_project_unit<'a>(&self, v: PropValue<'a>, unit: UnitOf) -> PropValue<'a> {
        if let UnitOf::Explicit(own) = unit {
            if let Some(&(from, to)) = self.other_units.get(&own) {
                // 3 ft are 0.9144 m, not 0.9144000000000001
                return v.map_numbers(&|x| format!("{:.14e}", from.convert(x, to)).parse().unwrap_or(x));
            }
        }
        let (Some(units), UnitOf::Explicit(own)) = (&self.project_units, unit) else { return v };
        v.map_numbers(&|x| units.in_project_unit(self.m, own, x).unwrap_or(x))
    }

    pub(super) fn name_of(&self, id: u64) -> Option<String> {
        attr::text(&self.m.args(id).ok()?, attr::NAME)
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

    /// The material definition of an object, or that of its type.
    pub(super) fn material_of(&self, id: u64) -> Option<u64> {
        self.material.get(&id).or_else(|| self.material.get(self.types.get(&id)?)).copied()
    }

    /// The classification codes of an object, or those of its type, each once.
    fn class_codes(&self, id: u64) -> Vec<String> {
        let own = self.classes.get(&id).or_else(|| self.classes.get(self.types.get(&id)?));
        let mut codes = Vec::new();
        for code in own.into_iter().flatten().filter_map(|&c| self.class_code(c)) {
            if !codes.contains(&code) {
                codes.push(code);
            }
        }
        codes
    }

    /// The code of a classification reference; its name, or that of a whole
    /// classification, when there is none.
    fn class_code(&self, class: u64) -> Option<String> {
        let e = self.m.get(class)?;
        let a = e.args().ok()?;
        match e.type_name() {
            "IFCCLASSIFICATIONREFERENCE" => attr::text(&a, attr::REFERENCE_CODE).filter(|c| !c.trim().is_empty()).or_else(|| attr::text(&a, attr::REFERENCE_NAME)),
            _ => attr::text(&a, attr::CLASSIFICATION_NAME),
        }
    }

    /// Record for one object (no check that it *is* an object).
    pub fn record(&self, e: &Entity) -> Record {
        // skip decoding when only id / type and relationships are needed
        let a = if self.need.attrs { e.args().unwrap_or_default() } else { Vec::new() };
        let st = |i: usize| attr::text(&a, i).map_or(FieldValue::Null, FieldValue::Str);
        let id = e.id();
        let mut fields: Vec<(&'static str, FieldValue)> = Vec::with_capacity(FIELDS.len());
        fields.push(("id", FieldValue::Num(id as f64)));
        fields.push(("type", FieldValue::Str(e.type_name().to_string())));
        let (guid, name, description) = attr::identity(e.type_name());
        let at = |i: Option<usize>| i.map_or(FieldValue::Null, st);
        fields.push(("guid", at(guid)));
        fields.push(("name", at(name)));
        fields.push(("description", at(description)));
        fields.push(("object_type", at(guid.map(|_| attr::OBJECT_TYPE))));
        // Tag: decided by the entity type. IfcElement attribute 7 (after
        // ObjectPlacement / Representation) and IfcTypeProduct attribute 7
        // (after HasPropertySets / RepresentationMaps); spatial elements have
        // LongName there instead, IfcProxy has Tag at 8, processes, controls,
        // resources, actors, groups and process / resource types have none.
        let tag = match e.type_name() {
            t if is_spatial(t) || is_non_product(t) => FieldValue::Null,
            "IFCPROXY" => st(attr::PROXY_TAG),
            t if is_type_object(t) => if is_type_product(t) { st(attr::TAG) } else { FieldValue::Null },
            // other products: attribute 5 must look like an ObjectPlacement
            _ if guid.is_some() && matches!(a.get(attr::OBJECT_PLACEMENT), Some(Value::Ref(_)) | Some(Value::Null)) => st(attr::TAG),
            _ => FieldValue::Null,
        };
        fields.push(("tag", tag));
        if self.need.spatial {
            let (c, s) = self.spatial(id);
            fields.push(("storey", s.and_then(|s| self.name_of(s)).map(FieldValue::Str).unwrap_or(FieldValue::Null)));
            fields.push(("container", c.and_then(|c| self.name_of(c)).map(FieldValue::Str).unwrap_or(FieldValue::Null)));
        }
        if self.need.types {
            fields.push(("type_name", self.types.get(&id).and_then(|&t| self.name_of(t)).map(FieldValue::Str).unwrap_or(FieldValue::Null)));
        }
        if self.need.material {
            let names = self.material_of(id).map(|mt| crate::common::material_names(self.m, mt)).unwrap_or_default();
            fields.push(("material", if names.is_empty() { FieldValue::Null } else { FieldValue::Str(names.join(" / ")) }));
        }
        if self.need.classification {
            let codes = self.class_codes(id);
            fields.push(("classification", if codes.is_empty() { FieldValue::Null } else { FieldValue::Str(codes.join(CODE_SEPARATOR)) }));
        }
        let mut props = Vec::new();
        if self.need.props {
            let sets = crate::pset::merged_with_units(self.m, &crate::pset::sets_of(self.m, &self.psets, id), |v, unit| prop_val(self.in_project_unit(v, unit)));
            for (set, ps) in sets {
                props.extend(ps.into_iter().map(|(k, v)| (set.clone(), k, v)));
            }
        }
        Record { id, fields, props }
    }
}

/// Type objects (IfcTypeObject and its subtypes): `*TYPE` entities and the
/// IFC2X3 door and window styles.
pub(crate) fn is_type_object(upper: &str) -> bool {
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
fn prop_val(v: PropValue<'_>) -> FieldValue {
    match v {
        PropValue::One(v) => FieldValue::from_value(&v),
        v => FieldValue::Json(v.to_json(|v| FieldValue::from_value(v).to_json())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::tests::model;

    #[test]
    fn materials_begin_with_their_name() {
        let s = "ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
            #1=IFCMATERIAL('Brick','red','masonry');\n\
            #2=IFCMATERIALLAYER(#1,0.1,$,'Outside',$,$,$);\n\
            #3=IFCMATERIALLAYERSET((#2),'Wall 100',$);\n\
            #4=IFCMATERIALLIST((#1));\n\
            ENDSEC;\nEND-ISO-10303-21;\n";
        let m = Model::from_bytes(s.as_bytes().to_vec()).unwrap();
        let builder = RecordBuilder::new(&m, NeededFields::all());
        let got: Vec<_> = (1..=4)
            .map(|id| {
                let r = builder.record(&m.get(id).unwrap());
                ["guid", "name", "description", "object_type", "tag"].map(|f| if let Some(FieldValue::Str(s)) = r.get(f) { s.clone() } else { "-".into() }).join(" ")
            })
            .collect();
        assert_eq!(got, ["- Brick red - -", "- Outside - - -", "- Wall 100 - - -", "- - - - -"]);
    }

    #[test]
    fn records_carry_spatial_type_material_and_props() {
        let m = model();
        let ix = RecordBuilder::new(&m, NeededFields::all());
        let r = ix.record(&m.get(10).unwrap());
        assert_eq!(r.get("name"), Some(&FieldValue::Str("W1".into())));
        assert_eq!(r.get("tag"), Some(&FieldValue::Str("T-10".into())));
        assert_eq!(r.get("storey"), Some(&FieldValue::Str("Level 1".into())));
        assert_eq!(r.get("container"), Some(&FieldValue::Str("Level 1".into())));
        assert_eq!(r.get("type_name"), Some(&FieldValue::Str("Basic 200".into())));
        assert_eq!(r.get("material"), Some(&FieldValue::Str("Concrete / Plaster".into())));
        assert_eq!(r.get("classification"), Some(&FieldValue::Str("21.10".into())), "from its type");
        assert_eq!(r.get("Pset_WallCommon.IsExternal"), Some(&FieldValue::Bool(true)));
        assert_eq!(r.get("pset_wallcommon.firerating"), Some(&FieldValue::Str("EI30".into())));
        assert_eq!(r.get("Qto_WallBaseQuantities.NetVolume"), Some(&FieldValue::Num(2.5)));
        let j = r.to_json(None);
        assert!(j.contains(r#""props":{"Pset_WallCommon":{"IsExternal":true,"FireRating":"EI30"},"Qto_WallBaseQuantities":{"Width":200,"NetVolume":2.5}}"#), "{j}");
        let j = r.to_json(Some(&["id".into(), "storey".into(), "Pset_WallCommon.FireRating".into(), "nope".into()]));
        assert_eq!(j, r#"{"id":10,"storey":"Level 1","Pset_WallCommon.FireRating":"EI30","nope":null}"#);
    }

    #[test]
    fn material_of_the_type_when_the_element_has_none() {
        let m = model();
        let ix = RecordBuilder::new(&m, NeededFields { material: true, ..Default::default() });
        let material = |id| ix.record(&m.get(id).unwrap()).get("material").cloned();
        assert_eq!(material(10), Some(FieldValue::Str("Concrete / Plaster".into())), "its own, not that of its type");
        assert_eq!(material(11), Some(FieldValue::Str("Steel".into())), "from its type");
        assert_eq!(material(12), Some(FieldValue::Null), "no type, no material");
    }

    #[test]
    fn first_of_several_material_associations() {
        let data = "#1=IFCWALL('0aS3BCk291UvhgP2a6eflL',$,'W',$,$,$,$,$,$);\n#2=IFCMATERIAL('Brick',$,$);\n#3=IFCMATERIAL('Wool',$,$);\n\
#4=IFCRELASSOCIATESMATERIAL('1aS3BCk291UvhgP2a6eflL',$,$,$,(#1),#2);\n#5=IFCRELASSOCIATESMATERIAL('2aS3BCk291UvhgP2a6eflL',$,$,$,(#1),#3);\n";
        let f = format!("ISO-10303-21;\nHEADER;FILE_SCHEMA(('IFC4'));ENDSEC;\nDATA;\n{data}ENDSEC;\nEND-ISO-10303-21;\n");
        let m = Model::from_bytes(f.into_bytes()).unwrap();
        let ix = RecordBuilder::new(&m, NeededFields { material: true, ..Default::default() });
        assert_eq!(ix.record(&m.get(1).unwrap()).get("material"), Some(&FieldValue::Str("Brick".into())), "as rules and IDS files read it");
    }

    #[test]
    fn type_objects_carry_their_own_property_sets() {
        let data = "#1=IFCPROPERTYSINGLEVALUE('Type Mark',$,IFCLABEL('W-200'),$);\n#2=IFCPROPERTYSET('0aS3BCk291UvhgP2a6eflL',$,'Identity Data',$,(#1));\n\
#3=IFCWALLTYPE('1aS3BCk291UvhgP2a6eflL',$,'Basic 200',$,$,(#2),$,$,$,.STANDARD.);\n#4=IFCWALLTYPE('2aS3BCk291UvhgP2a6eflL',$,'Bare',$,$,$,$,$,$,.STANDARD.);\n\
#5=IFCWALL('3aS3BCk291UvhgP2a6eflL',$,'W1',$,$,$,$,$,$);\n#6=IFCRELDEFINESBYTYPE('4aS3BCk291UvhgP2a6eflL',$,$,$,(#5),#3);\n";
        let f = format!("ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('IFC4'));ENDSEC;\nDATA;\n{data}ENDSEC;\nEND-ISO-10303-21;\n");
        let m = Model::from_bytes(f.into_bytes()).unwrap();
        // with attributes decoded and without (props only)
        for need in [NeededFields::all(), NeededFields { props: true, ..NeededFields::default() }] {
            let ix = RecordBuilder::new(&m, need);
            assert_eq!(ix.record(&m.get(3).unwrap()).get("Identity Data.Type Mark"), Some(&FieldValue::Str("W-200".into())));
            assert_eq!(ix.record(&m.get(5).unwrap()).get("Identity Data.Type Mark"), Some(&FieldValue::Str("W-200".into())), "inherited by the occurrence");
            assert!(ix.record(&m.get(4).unwrap()).props.is_empty());
        }
    }
}
