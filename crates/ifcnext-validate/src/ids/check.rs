//! IDS facets checked natively, with the semantics of the IDS 1.0
//! documentation and of buildingSMART's test cases. The IDS importer writes
//! each facet as `ids_facet('{...}')` in a rule's formula; the formula
//! function evaluates it here on the current element.
//!
//! * **entity**: the class exactly (no subtypes); the predefined type is the
//!   element's, else its type object's, and a `USERDEFINED` one also matches
//!   its user-defined text (`ObjectType`, `ElementType`, `ProcessType`). In
//!   IFC2X3, the IFC4 classes of the mapping table (`IFCAIRTERMINAL`) are the
//!   occurrence class with that type object (`IfcFlowTerminal` typed by
//!   `IfcAirTerminalType`).
//! * **attribute**: any explicit attribute of the schema, by exact name or a
//!   restriction over names; null is absent, an empty text or list and an
//!   unknown logical are present but never pass; references, lists and
//!   selects exist but never match a value; derived, inverse and unknown
//!   attributes always fail.
//! * **property**: property sets of the element, of its type object (the
//!   occurrence's override them, property by property), of a material, and
//!   predefined sets (`IfcDoorPanelProperties`); quantities count as
//!   properties of their measure. Every property the names match must pass;
//!   a list, enumerated, table or bounded property passes when one of its
//!   values matches (all of them for a range); `dataType` must be the
//!   value's type. Measures are compared in SI units.
//! * **classification**: references of the element, and of its type for the
//!   systems the element has none of; the system is the root
//!   `IfcClassification`'s name.
//! * **material**: names and categories of the materials, layers, profiles
//!   and constituents, and the set names; the type's when the element has
//!   none.
//! * **partOf**: the relation followed recursively (aggregation, nesting,
//!   groups, containment, voids and fills), or all of them when none is
//!   given; nested parts are part of their host, not the other way round.

use super::schema::{self, Found, Kind, Schema};
use super::value::{ModelValue, Val};
use crate::eval::Ctx;
use ifcnext::{FxMap, Model, Value};
use serde_json::{json, Map, Value as J};
use std::cell::RefCell;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Card {
    Required,
    Optional,
    Prohibited,
}

impl Card {
    pub fn name(self) -> &'static str {
        match self {
            Card::Required => "required",
            Card::Optional => "optional",
            Card::Prohibited => "prohibited",
        }
    }
}

/// An entity facet (also the whole of a partOf facet).
#[derive(Debug, Clone)]
pub struct EntitySpec {
    pub name: Val,
    pub predefined: Option<Val>,
}

#[derive(Debug, Clone)]
pub enum Facet {
    Entity(EntitySpec),
    Attribute { name: Val, value: Option<Val> },
    Property { set: Val, name: Val, data_type: Option<String>, value: Option<Val> },
    Classification { system: Option<Val>, value: Option<Val> },
    Material { value: Option<Val> },
    PartOf { relation: Option<String>, entity: EntitySpec },
}

/// A facet with its cardinality.
#[derive(Debug, Clone)]
pub struct Check {
    pub facet: Facet,
    pub card: Card,
}

/// The IDS relations of partOf.
pub const RELATIONS: &[&str] = &["IFCRELAGGREGATES", "IFCRELASSIGNSTOGROUP", "IFCRELCONTAINEDINSPATIALSTRUCTURE", "IFCRELNESTS", "IFCRELVOIDSELEMENT IFCRELFILLSELEMENT", "IFCRELVOIDSELEMENT", "IFCRELFILLSELEMENT"];

fn optional_value(j: &J, k: &str) -> Result<Option<Val>, String> {
    j.get(k).filter(|x| !x.is_null()).map(Val::from_json).transpose()
}

fn entity_json(e: &EntitySpec) -> J {
    json!({"name": e.name.to_json(), "predefinedType": e.predefined.as_ref().map(Val::to_json)})
}

fn entity_from(j: &J) -> Result<EntitySpec, String> {
    Ok(EntitySpec { name: Val::from_json(j.get("name").ok_or("an entity without name")?)?, predefined: optional_value(j, "predefinedType")? })
}

impl Check {
    pub fn to_json(&self) -> J {
        let mut o = Map::new();
        let mut put = |k: &str, v: J| {
            if !v.is_null() {
                o.insert(k.into(), v);
            }
        };
        let v = |x: &Option<Val>| x.as_ref().map(Val::to_json).unwrap_or(J::Null);
        match &self.facet {
            Facet::Entity(e) => {
                put("facet", "entity".into());
                put("name", e.name.to_json());
                put("predefinedType", v(&e.predefined));
            }
            Facet::Attribute { name, value } => {
                put("facet", "attribute".into());
                put("name", name.to_json());
                put("value", v(value));
            }
            Facet::Property { set, name, data_type, value } => {
                put("facet", "property".into());
                put("propertySet", set.to_json());
                put("baseName", name.to_json());
                put("dataType", data_type.as_deref().map(J::from).unwrap_or(J::Null));
                put("value", v(value));
            }
            Facet::Classification { system, value } => {
                put("facet", "classification".into());
                put("system", v(system));
                put("value", v(value));
            }
            Facet::Material { value } => {
                put("facet", "material".into());
                put("value", v(value));
            }
            Facet::PartOf { relation, entity } => {
                put("facet", "partOf".into());
                put("relation", relation.as_deref().map(J::from).unwrap_or(J::Null));
                put("entity", entity_json(entity));
            }
        }
        if self.card != Card::Required {
            put("cardinality", self.card.name().into());
        }
        J::Object(o)
    }

    pub fn from_json(j: &J) -> Result<Check, String> {
        let card = match j.get("cardinality").and_then(J::as_str).unwrap_or("required") {
            "required" => Card::Required,
            "optional" => Card::Optional,
            "prohibited" => Card::Prohibited,
            c => return Err(format!("cardinality {c:?} is not required, optional or prohibited")),
        };
        let req = |k: &str| -> Result<Val, String> { Val::from_json(j.get(k).ok_or_else(|| format!("missing {k}"))?) };
        let facet = match j.get("facet").and_then(J::as_str).unwrap_or("") {
            "entity" => Facet::Entity(entity_from(j)?),
            "attribute" => Facet::Attribute { name: req("name")?, value: optional_value(j, "value")? },
            "property" => Facet::Property { set: req("propertySet")?, name: req("baseName")?, data_type: j.get("dataType").and_then(J::as_str).map(str::to_ascii_uppercase), value: optional_value(j, "value")? },
            "classification" => Facet::Classification { system: optional_value(j, "system")?, value: optional_value(j, "value")? },
            "material" => Facet::Material { value: optional_value(j, "value")? },
            "partOf" => {
                let relation = j.get("relation").and_then(J::as_str).map(str::to_ascii_uppercase).filter(|r| !r.is_empty());
                if let Some(r) = &relation {
                    if !RELATIONS.contains(&r.as_str()) {
                        return Err(format!("partOf relation {r} is not one of {}", RELATIONS[..5].join(", ")));
                    }
                }
                Facet::PartOf { relation, entity: entity_from(j.get("entity").ok_or("a partOf without entity")?)? }
            }
            f => return Err(format!("unknown facet {f:?}")),
        };
        Ok(Check { facet, card })
    }
}

thread_local! {
    static PARSED: RefCell<FxMap<String, Arc<Check>>> = RefCell::new(FxMap::default());
}

/// The facet of an `ids_facet()` argument, parsed once per thread.
pub fn parsed(src: &str) -> Result<Arc<Check>, String> {
    if let Some(c) = PARSED.with(|p| p.borrow().get(src).cloned()) {
        return Ok(c);
    }
    let j: J = serde_json::from_str(src).map_err(|e| format!("ids_facet(): not a facet: {e}"))?;
    let c = Arc::new(Check::from_json(&j)?);
    PARSED.with(|p| {
        let mut p = p.borrow_mut();
        // the patterns of one facet can be several MiB
        if p.len() >= 256 {
            p.clear();
        }
        p.insert(src.to_string(), c.clone());
    });
    Ok(c)
}

// ------------------------------------------------------------------ index

type Multi = FxMap<u64, Vec<u64>>;

/// The relationships the facets follow, read once per run.
#[derive(Default)]
pub struct Index {
    type_of: FxMap<u64, u64>,
    psets: Multi,
    material_psets: Multi,
    material: FxMap<u64, u64>,
    classes: Multi,
    aggregate: FxMap<u64, u64>,
    nest: FxMap<u64, u64>,
    contained: FxMap<u64, u64>,
    groups: Multi,
    void_host: FxMap<u64, u64>,
    filled: FxMap<u64, u64>,
}

fn refs(a: &[Value], i: usize) -> Vec<u64> {
    match a.get(i) {
        Some(v) if v.as_list().is_some() => v.as_refs(),
        Some(v) => v.as_ref().into_iter().collect(),
        None => Vec::new(),
    }
}

fn push(m: &mut Multi, k: u64, v: u64) {
    let e = m.entry(k).or_default();
    if !e.contains(&v) {
        e.push(v);
    }
}

impl Index {
    pub fn build(m: &Model) -> Index {
        let mut ix = Index::default();
        let each = |ty: &str, a: usize, b: usize, f: &mut dyn FnMut(u64, u64)| {
            for e in m.by_type(ty) {
                let Ok(args) = e.args() else { continue };
                for x in refs(&args, a) {
                    for y in refs(&args, b) {
                        if x != y {
                            f(x, y);
                        }
                    }
                }
            }
        };
        each("IFCRELDEFINESBYTYPE", 4, 5, &mut |o, t| {
            ix.type_of.entry(o).or_insert(t);
        });
        each("IFCRELDEFINESBYPROPERTIES", 4, 5, &mut |o, p| push(&mut ix.psets, o, p));
        each("IFCRELASSOCIATESMATERIAL", 4, 5, &mut |o, s| {
            ix.material.entry(o).or_insert(s);
        });
        each("IFCRELASSOCIATESCLASSIFICATION", 4, 5, &mut |o, c| push(&mut ix.classes, o, c));
        // IFC4: classifications of resources without a GlobalId (materials, ...)
        each("IFCEXTERNALREFERENCERELATIONSHIP", 3, 2, &mut |o, c| {
            if matches!(m.type_of(c), Some("IFCCLASSIFICATIONREFERENCE" | "IFCCLASSIFICATION")) {
                push(&mut ix.classes, o, c)
            }
        });
        each("IFCRELAGGREGATES", 5, 4, &mut |p, w| {
            ix.aggregate.entry(p).or_insert(w);
        });
        each("IFCRELNESTS", 5, 4, &mut |p, w| {
            ix.nest.entry(p).or_insert(w);
        });
        each("IFCRELCONTAINEDINSPATIALSTRUCTURE", 4, 5, &mut |e, s| {
            ix.contained.entry(e).or_insert(s);
        });
        for ty in ["IFCRELASSIGNSTOGROUP", "IFCRELASSIGNSTOGROUPBYFACTOR"] {
            each(ty, 4, 6, &mut |o, g| push(&mut ix.groups, o, g));
        }
        each("IFCRELVOIDSELEMENT", 5, 4, &mut |o, h| {
            ix.void_host.entry(o).or_insert(h);
        });
        each("IFCRELFILLSELEMENT", 5, 4, &mut |e, o| {
            ix.filled.entry(e).or_insert(o);
        });
        // properties of materials: IFC4 IfcMaterialProperties(Name, Description, Properties, Material),
        // IFC2X3 IfcMaterialProperties subtypes (Material first)
        let sch = schema::of(&m.schema());
        for t in m.type_names() {
            let at = if sch.is_a(t, "IFCEXTENDEDPROPERTIES") || t == "IFCMATERIALPROPERTIES" && sch.position(t, "Material") == Some(3) {
                sch.position(t, "Material")
            } else if sch.is_a(t, "IFCMATERIALPROPERTIES") {
                Some(0)
            } else {
                None
            };
            let Some(at) = at else { continue };
            for e in m.by_type(t) {
                let Ok(a) = e.args() else { continue };
                for mat in refs(&a, at) {
                    push(&mut ix.material_psets, mat, e.id());
                }
            }
        }
        ix
    }
}

// ------------------------------------------------------------------ values

/// What a model value is, for a facet.
#[derive(Debug, Clone, PartialEq)]
enum ValueState {
    /// `$` or `*`.
    Absent,
    /// `''`, `()` or an unknown logical: there, but never passes.
    Empty,
    /// A value to compare.
    Is(ModelValue),
    /// A reference, a list, a select: there, but not a value to compare.
    Other,
    /// A measure in a project unit that cannot be converted to SI: why.
    UnknownUnit(String),
}

/// A typed value of a property: its type (`IFCLABEL`) and value.
#[derive(Debug, Clone)]
struct TypedValue {
    ty: Option<String>,
    state: ValueState,
}

/// A property's values.
#[derive(Debug, Clone)]
enum PropertyValue {
    List(Vec<TypedValue>),
    Bounded { lower: TypedValue, upper: TypedValue, set: TypedValue },
}

/// The SI symbol and the project unit type of a measure.
fn measure_unit(ty: &str) -> Option<(&'static str, &'static str)> {
    Some(match ty {
        "IFCLENGTHMEASURE" | "IFCPOSITIVELENGTHMEASURE" | "IFCNONNEGATIVELENGTHMEASURE" => ("m", "LENGTHUNIT"),
        "IFCAREAMEASURE" => ("m2", "AREAUNIT"),
        "IFCVOLUMEMEASURE" => ("m3", "VOLUMEUNIT"),
        "IFCPLANEANGLEMEASURE" | "IFCPOSITIVEPLANEANGLEMEASURE" => ("rad", "PLANEANGLEUNIT"),
        "IFCMASSMEASURE" => ("kg", "MASSUNIT"),
        "IFCTIMEMEASURE" => ("s", "TIMEUNIT"),
        _ => return None,
    })
}

/// A value of measure `ty` in the project's unit, in SI units.
fn to_si(cx: &Ctx, ty: Option<&str>, x: f64) -> ValueState {
    let real = |x: f64| ValueState::Is(ModelValue::Real(x));
    let Some((si, unit_type)) = ty.and_then(measure_unit) else { return real(x) };
    let Some(from) = cx.units.symbol(unit_type) else { return real(x) };
    // the symbol of IfcSIUnit days is `d`
    let from = if from == "d" { "day" } else { from };
    match crate::units::convert(x, from, si) {
        Ok(x) => real(x),
        Err(e) => ValueState::UnknownUnit(format!("the project's {unit_type} cannot be converted to {si}: {e}")),
    }
}

/// A raw value of the model under kind `kind` (`None`: from its own type).
fn value_state(cx: &Ctx, v: &Value, kind: Option<Kind>, ty: Option<&str>) -> ValueState {
    match v {
        Value::Null | Value::Derived => ValueState::Absent,
        Value::List(l) if l.is_empty() => ValueState::Empty,
        Value::List(_) | Value::Ref(_) | Value::Binary(_) => ValueState::Other,
        Value::Typed(t, inner) => {
            if matches!(kind, Some(Kind::Select)) {
                return ValueState::Other;
            }
            let t = std::str::from_utf8(t).unwrap_or("").to_ascii_uppercase();
            value_state(cx, inner, None, Some(&t))
        }
        _ if matches!(kind, Some(Kind::Entity | Kind::Select | Kind::Aggregate | Kind::Binary)) => ValueState::Other,
        Value::Str(_) => match v.as_str() {
            Some(s) if s.is_empty() => ValueState::Empty,
            Some(s) => ValueState::Is(ModelValue::Text(s.into_owned())),
            None => ValueState::Absent,
        },
        Value::Enum(_) => {
            let e = v.as_enum().unwrap_or("");
            let logical = matches!(kind, Some(Kind::Boolean | Kind::Logical)) || matches!(ty, Some("IFCBOOLEAN" | "IFCLOGICAL"));
            match (logical, e) {
                (true, "T" | "TRUE") => ValueState::Is(ModelValue::Bool(true)),
                (true, "F" | "FALSE") => ValueState::Is(ModelValue::Bool(false)),
                (true, _) => ValueState::Empty,
                _ => ValueState::Is(ModelValue::Text(e.to_string())),
            }
        }
        Value::Int(i) => {
            if matches!(kind, Some(Kind::Real)) || ty.is_some_and(|t| measure_unit(t).is_some()) {
                to_si(cx, ty, *i as f64)
            } else {
                ValueState::Is(ModelValue::Int(*i))
            }
        }
        Value::Real(r) => to_si(cx, ty, *r),
    }
}

// ------------------------------------------------------------------ check

/// Evaluate `c` on element `id`: false also when it cannot be checked (see [`evaluate`]).
pub fn eval(cx: &Ctx, id: u64, c: &Check) -> bool {
    evaluate(cx, id, c).unwrap_or(false)
}

/// Evaluate `c` on element `id`; an error when a value to compare is in an unknown unit.
pub fn evaluate(cx: &Ctx, id: u64, c: &Check) -> Result<bool, String> {
    let e = Eval { cx, model: cx.model, schema: schema::of(&cx.schema), index: cx.ids_index(), unknown_unit: RefCell::new(None) };
    let (present, ok) = match &c.facet {
        Facet::Entity(s) => {
            let ok = e.entity(id, s);
            (ok, ok)
        }
        Facet::Attribute { name, value } => match e.attribute(id, name, value.as_ref()) {
            Some(x) => x,
            // an attribute the schema does not have, or cannot check: always fails
            None => return Ok(false),
        },
        Facet::Property { set, name, data_type, value } => e.property(id, set, name, data_type.as_deref(), value.as_ref()),
        Facet::Classification { system, value } => e.classification(id, system.as_ref(), value.as_ref()),
        Facet::Material { value } => e.material(id, value.as_ref()),
        Facet::PartOf { relation, entity } => e.part_of(id, relation.as_deref(), entity),
    };
    let has_value = match &c.facet {
        Facet::Entity(_) | Facet::PartOf { .. } => true,
        Facet::Attribute { value, .. } | Facet::Material { value } => value.is_some(),
        Facet::Property { value, data_type, .. } => value.is_some() || data_type.is_some(),
        Facet::Classification { system, value } => system.is_some() || value.is_some(),
    };
    if let (false, Some(why)) = (ok, e.unknown_unit.take()) {
        return Err(why);
    }
    Ok(match c.card {
        Card::Required => ok,
        Card::Optional => !present || ok,
        Card::Prohibited if has_value => !ok,
        Card::Prohibited => !present,
    })
}

struct Eval<'a, 'm> {
    cx: &'a Ctx<'m>,
    model: &'m Model,
    schema: &'static Schema,
    index: &'a Index,
    /// Why a value could not be compared.
    unknown_unit: RefCell<Option<String>>,
}

/// IFC2X3 occurrence and type of the IFC4 classes the IDS names (the IDS
/// "IFC2X3 occurrence type mapping table").
const MAP_2X3: &[(&str, &str, &str)] = &[
    ("IFCFURNITURE", "IFCFURNISHINGELEMENT", "IFCFURNITURETYPE"),
    ("IFCSYSTEMFURNITUREELEMENT", "IFCFURNISHINGELEMENT", "IFCSYSTEMFURNITUREELEMENTTYPE"),
    ("IFCACTUATOR", "IFCDISTRIBUTIONCONTROLELEMENT", "IFCACTUATORTYPE"),
    ("IFCALARM", "IFCDISTRIBUTIONCONTROLELEMENT", "IFCALARMTYPE"),
    ("IFCCONTROLLER", "IFCDISTRIBUTIONCONTROLELEMENT", "IFCCONTROLLERTYPE"),
    ("IFCFLOWINSTRUMENT", "IFCDISTRIBUTIONCONTROLELEMENT", "IFCFLOWINSTRUMENTTYPE"),
    ("IFCSENSOR", "IFCDISTRIBUTIONCONTROLELEMENT", "IFCSENSORTYPE"),
    ("IFCAIRTOAIRHEATRECOVERY", "IFCENERGYCONVERSIONDEVICE", "IFCAIRTOAIRHEATRECOVERYTYPE"),
    ("IFCBOILER", "IFCENERGYCONVERSIONDEVICE", "IFCBOILERTYPE"),
    ("IFCCHILLER", "IFCENERGYCONVERSIONDEVICE", "IFCCHILLERTYPE"),
    ("IFCCOIL", "IFCENERGYCONVERSIONDEVICE", "IFCCOILTYPE"),
    ("IFCCONDENSER", "IFCENERGYCONVERSIONDEVICE", "IFCCONDENSERTYPE"),
    ("IFCCOOLEDBEAM", "IFCENERGYCONVERSIONDEVICE", "IFCCOOLEDBEAMTYPE"),
    ("IFCCOOLINGTOWER", "IFCENERGYCONVERSIONDEVICE", "IFCCOOLINGTOWERTYPE"),
    ("IFCELECTRICGENERATOR", "IFCENERGYCONVERSIONDEVICE", "IFCELECTRICGENERATORTYPE"),
    ("IFCELECTRICMOTOR", "IFCENERGYCONVERSIONDEVICE", "IFCELECTRICMOTORTYPE"),
    ("IFCEVAPORATIVECOOLER", "IFCENERGYCONVERSIONDEVICE", "IFCEVAPORATIVECOOLERTYPE"),
    ("IFCEVAPORATOR", "IFCENERGYCONVERSIONDEVICE", "IFCEVAPORATORTYPE"),
    ("IFCHEATEXCHANGER", "IFCENERGYCONVERSIONDEVICE", "IFCHEATEXCHANGERTYPE"),
    ("IFCHUMIDIFIER", "IFCENERGYCONVERSIONDEVICE", "IFCHUMIDIFIERTYPE"),
    ("IFCMOTORCONNECTION", "IFCENERGYCONVERSIONDEVICE", "IFCMOTORCONNECTIONTYPE"),
    ("IFCSPACEHEATER", "IFCENERGYCONVERSIONDEVICE", "IFCSPACEHEATERTYPE"),
    ("IFCTRANSFORMER", "IFCENERGYCONVERSIONDEVICE", "IFCTRANSFORMERTYPE"),
    ("IFCTUBEBUNDLE", "IFCENERGYCONVERSIONDEVICE", "IFCTUBEBUNDLETYPE"),
    ("IFCUNITARYEQUIPMENT", "IFCENERGYCONVERSIONDEVICE", "IFCUNITARYEQUIPMENTTYPE"),
    ("IFCAIRTERMINALBOX", "IFCFLOWCONTROLLER", "IFCAIRTERMINALBOXTYPE"),
    ("IFCDAMPER", "IFCFLOWCONTROLLER", "IFCDAMPERTYPE"),
    ("IFCELECTRICDISTRIBUTIONBOARD", "IFCFLOWCONTROLLER", "IFCELECTRICDISTRIBUTIONBOARDTYPE"),
    ("IFCELECTRICTIMECONTROL", "IFCFLOWCONTROLLER", "IFCELECTRICTIMECONTROLTYPE"),
    ("IFCFLOWMETER", "IFCFLOWCONTROLLER", "IFCFLOWMETERTYPE"),
    ("IFCPROTECTIVEDEVICE", "IFCFLOWCONTROLLER", "IFCPROTECTIVEDEVICETYPE"),
    ("IFCSWITCHINGDEVICE", "IFCFLOWCONTROLLER", "IFCSWITCHINGDEVICETYPE"),
    ("IFCVALVE", "IFCFLOWCONTROLLER", "IFCVALVETYPE"),
    ("IFCCABLECARRIERFITTING", "IFCFLOWFITTING", "IFCCABLECARRIERFITTINGTYPE"),
    ("IFCDUCTFITTING", "IFCFLOWFITTING", "IFCDUCTFITTINGTYPE"),
    ("IFCJUNCTIONBOX", "IFCFLOWFITTING", "IFCJUNCTIONBOXTYPE"),
    ("IFCPIPEFITTING", "IFCFLOWFITTING", "IFCPIPEFITTINGTYPE"),
    ("IFCCOMPRESSOR", "IFCFLOWMOVINGDEVICE", "IFCCOMPRESSORTYPE"),
    ("IFCFAN", "IFCFLOWMOVINGDEVICE", "IFCFANTYPE"),
    ("IFCPUMP", "IFCFLOWMOVINGDEVICE", "IFCPUMPTYPE"),
    ("IFCCABLECARRIERSEGMENT", "IFCFLOWSEGMENT", "IFCCABLECARRIERSEGMENTTYPE"),
    ("IFCCABLESEGMENT", "IFCFLOWSEGMENT", "IFCCABLESEGMENTTYPE"),
    ("IFCDUCTSEGMENT", "IFCFLOWSEGMENT", "IFCDUCTSEGMENTTYPE"),
    ("IFCPIPESEGMENT", "IFCFLOWSEGMENT", "IFCPIPESEGMENTTYPE"),
    ("IFCELECTRICFLOWSTORAGEDEVICE", "IFCFLOWSTORAGEDEVICE", "IFCELECTRICFLOWSTORAGEDEVICETYPE"),
    ("IFCTANK", "IFCFLOWSTORAGEDEVICE", "IFCTANKTYPE"),
    ("IFCAIRTERMINAL", "IFCFLOWTERMINAL", "IFCAIRTERMINALTYPE"),
    ("IFCELECTRICAPPLIANCE", "IFCFLOWTERMINAL", "IFCELECTRICAPPLIANCETYPE"),
    ("IFCFIRESUPPRESSIONTERMINAL", "IFCFLOWTERMINAL", "IFCFIRESUPPRESSIONTERMINALTYPE"),
    ("IFCLAMP", "IFCFLOWTERMINAL", "IFCLAMPTYPE"),
    ("IFCLIGHTFIXTURE", "IFCFLOWTERMINAL", "IFCLIGHTFIXTURETYPE"),
    ("IFCOUTLET", "IFCFLOWTERMINAL", "IFCOUTLETTYPE"),
    ("IFCSANITARYTERMINAL", "IFCFLOWTERMINAL", "IFCSANITARYTERMINALTYPE"),
    ("IFCSTACKTERMINAL", "IFCFLOWTERMINAL", "IFCSTACKTERMINALTYPE"),
    ("IFCWASTETERMINAL", "IFCFLOWTERMINAL", "IFCWASTETERMINALTYPE"),
    ("IFCDUCTSILENCER", "IFCFLOWTREATMENTDEVICE", "IFCDUCTSILENCERTYPE"),
    ("IFCFILTER", "IFCFLOWTREATMENTDEVICE", "IFCFILTERTYPE"),
];

/// The IFC2X3 occurrence classes an entity name stands for (for a rule's types).
pub fn occurrence_2x3(name: &str) -> Option<&'static str> {
    MAP_2X3.iter().find(|x| x.0 == name).map(|x| x.1)
}

/// Longest walk up a relation.
const MAX_DEPTH: usize = 64;

impl Eval<'_, '_> {
    /// Whether the value `state` is one that `wanted` allows.
    fn matches(&self, state: &ValueState, wanted: &Val) -> bool {
        match state {
            ValueState::Is(x) => wanted.matches(x),
            ValueState::UnknownUnit(why) => {
                *self.unknown_unit.borrow_mut() = Some(why.clone());
                false
            }
            _ => false,
        }
    }

    fn ty(&self, id: u64) -> &str {
        self.model.type_of(id).unwrap_or("")
    }

    fn arg_named(&self, id: u64, name: &str) -> Option<Value<'_>> {
        let i = self.schema.position(self.ty(id), name)?;
        self.model.args(id).ok()?.into_iter().nth(i)
    }

    fn text_named(&self, id: u64, name: &str) -> Option<String> {
        self.arg_named(id, name)?.as_str().map(|s| s.into_owned()).filter(|s| !s.is_empty())
    }

    fn is_type_object(&self, id: u64) -> bool {
        self.schema.is_a(self.ty(id), "IFCTYPEOBJECT")
    }

    /// The predefined types an element matches: its own (and the user-defined
    /// text of a `USERDEFINED` one), else its type object's.
    fn predefined(&self, id: u64, depth: usize) -> Vec<String> {
        let raw = self.arg_named(id, "PredefinedType").and_then(|v| v.as_enum().map(str::to_string));
        match raw.as_deref() {
            Some("USERDEFINED") => {
                let mut out = vec!["USERDEFINED".to_string()];
                let user = if self.is_type_object(id) { ["ElementType", "ProcessType", "ResourceType"].iter().find_map(|n| self.text_named(id, n)) } else { self.text_named(id, "ObjectType") };
                out.extend(user);
                out
            }
            Some(p) if p != "NOTDEFINED" => vec![p.to_string()],
            _ => {
                let inherited = match self.index.type_of.get(&id) {
                    Some(&t) if depth < 2 && !self.is_type_object(id) => self.predefined(t, depth + 1),
                    _ => Vec::new(),
                };
                if inherited.is_empty() {
                    raw.into_iter().collect()
                } else {
                    inherited
                }
            }
        }
    }

    fn entity(&self, id: u64, s: &EntitySpec) -> bool {
        let ty = self.ty(id);
        let mut ok = s.name.matches_name(ty);
        if !ok && self.cx.schema.to_ascii_uppercase().starts_with("IFC2X3") {
            // IFC4 names of IFC2X3 occurrences typed by a type object
            let type_class = self.index.type_of.get(&id).map(|t| self.ty(*t)).unwrap_or("");
            ok = MAP_2X3.iter().any(|(n, occ, t)| *occ == ty && *t == type_class && s.name.matches_name(n));
        }
        if !ok {
            return false;
        }
        match &s.predefined {
            Some(p) => self.predefined(id, 0).iter().any(|x| p.matches_name(x)),
            None => true,
        }
    }

    /// `(present, ok)`, `None` when the attribute is unknown, derived or
    /// inverse (an attribute an IDS cannot check: it always fails).
    fn attribute(&self, id: u64, name: &Val, value: Option<&Val>) -> Option<(bool, bool)> {
        let ty = self.ty(id);
        let attrs: Vec<(usize, schema::Attr)> = match name.simple() {
            Some(n) => match self.schema.find(ty, n) {
                Some(Found::Explicit(i, a)) => vec![(i, a)],
                _ => return None,
            },
            None => self.schema.attributes(ty).into_iter().filter(|(_, a)| name.matches_name(a.name)).collect(),
        };
        let args = self.model.args(id).unwrap_or_default();
        let mut present = false;
        let mut ok = false;
        for (i, a) in attrs {
            let Some(v) = args.get(i) else { continue };
            let state = value_state(self.cx, v, Some(a.kind), a.ty);
            if state == ValueState::Absent {
                continue;
            }
            present = true;
            ok |= match (&state, value) {
                (ValueState::Empty, _) => false,
                (_, None) => true,
                (state, Some(val)) => self.matches(state, val),
            };
        }
        Some((present, ok))
    }

    // ------------------------------------------------------------ properties

    /// The typed value of one property value.
    fn typed_value(&self, v: Option<&Value>) -> TypedValue {
        let Some(v) = v else { return TypedValue { ty: None, state: ValueState::Absent } };
        let ty = v.type_name().map(str::to_ascii_uppercase);
        TypedValue { state: value_state(self.cx, v, None, ty.as_deref()), ty }
    }

    fn typed_values(&self, v: Option<&Value>) -> Vec<TypedValue> {
        match v.and_then(|v| v.as_list()) {
            Some(l) => l.iter().map(|x| self.typed_value(Some(x))).collect(),
            None => Vec::new(),
        }
    }

    /// One property or quantity: its name and values.
    fn read_property(&self, id: u64) -> Option<(String, PropertyValue)> {
        let e = self.model.get(id)?;
        let a = e.args().ok()?;
        let name = a.first()?.as_str()?.into_owned();
        let quantity = |ty: &str| PropertyValue::List(vec![TypedValue { state: a.get(3).map(|v| value_state(self.cx, v, Some(Kind::Real), Some(ty))).unwrap_or(ValueState::Absent), ty: Some(ty.to_string()) }]);
        let pv = match e.type_name() {
            "IFCPROPERTYSINGLEVALUE" => PropertyValue::List(vec![self.typed_value(a.get(2))]),
            "IFCPROPERTYENUMERATEDVALUE" | "IFCPROPERTYLISTVALUE" => PropertyValue::List(self.typed_values(a.get(2))),
            "IFCPROPERTYTABLEVALUE" => PropertyValue::List(self.typed_values(a.get(2)).into_iter().chain(self.typed_values(a.get(3))).collect()),
            "IFCPROPERTYBOUNDEDVALUE" => PropertyValue::Bounded { upper: self.typed_value(a.get(2)), lower: self.typed_value(a.get(3)), set: self.typed_value(a.get(5)) },
            "IFCPROPERTYREFERENCEVALUE" => PropertyValue::List(vec![TypedValue { ty: None, state: if a.get(3).is_some_and(|v| !v.is_null()) { ValueState::Other } else { ValueState::Absent } }]),
            "IFCQUANTITYLENGTH" => quantity("IFCLENGTHMEASURE"),
            "IFCQUANTITYAREA" => quantity("IFCAREAMEASURE"),
            "IFCQUANTITYVOLUME" => quantity("IFCVOLUMEMEASURE"),
            "IFCQUANTITYCOUNT" => {
                let state = a.get(3).map(|v| value_state(self.cx, v, None, None)).unwrap_or(ValueState::Absent);
                PropertyValue::List(vec![TypedValue { ty: Some("IFCCOUNTMEASURE".into()), state }])
            }
            "IFCQUANTITYWEIGHT" => quantity("IFCMASSMEASURE"),
            "IFCQUANTITYTIME" => quantity("IFCTIMEMEASURE"),
            "IFCQUANTITYNUMBER" => quantity("IFCNUMERICMEASURE"),
            _ => return None,
        };
        Some((name, pv))
    }

    /// One property definition: its set name and properties.
    fn read_property_set(&self, id: u64) -> Option<(String, Vec<(String, PropertyValue)>)> {
        let e = self.model.get(id)?;
        let a = e.args().ok()?;
        let ty = e.type_name();
        let props = |name_at: usize, list_at: usize| {
            let name = a.get(name_at).and_then(|v| v.as_str()).map(|s| s.into_owned()).unwrap_or_default();
            let props: Vec<(String, PropertyValue)> = refs(&a, list_at).into_iter().filter_map(|p| self.read_property(p)).collect();
            Some((name, props))
        };
        match ty {
            "IFCPROPERTYSET" => props(2, 4),
            "IFCELEMENTQUANTITY" => props(2, 5),
            "IFCEXTENDEDMATERIALPROPERTIES" => props(3, 1),
            _ if self.schema.is_a(ty, "IFCEXTENDEDPROPERTIES") => props(0, 2),
            _ => {
                // a predefined property set: its attributes are the properties
                let predefined = self.schema.is_a(ty, "IFCPREDEFINEDPROPERTYSET") || self.schema.is_a(ty, "IFCPROPERTYSETDEFINITION") || self.schema.is_a(ty, "IFCMATERIALPROPERTIES");
                if !predefined {
                    return None;
                }
                let own: Vec<&str> = ["IFCROOT", "IFCPROPERTYDEFINITION", "IFCPROPERTYSETDEFINITION", "IFCPREDEFINEDPROPERTYSET", "IFCMATERIALPROPERTIES"].into_iter().collect();
                let base: Vec<String> = own.iter().flat_map(|t| self.schema.attributes(t).into_iter().map(|(_, a)| a.name.to_string())).collect();
                let name = self.text_named(id, "Name").unwrap_or_else(|| ty.to_string());
                let mut out = Vec::new();
                for (i, at) in self.schema.attributes(ty) {
                    if base.iter().any(|b| b == at.name) {
                        continue;
                    }
                    let Some(v) = a.get(i) else { continue };
                    out.push((at.name.to_string(), PropertyValue::List(vec![TypedValue { ty: at.ty.map(str::to_string), state: value_state(self.cx, v, Some(at.kind), at.ty) }])));
                }
                Some((name, out))
            }
        }
    }

    /// Every property of an element: `(set, property, values)`, the
    /// occurrence's over its type's.
    fn properties(&self, id: u64) -> (Vec<String>, Vec<(String, String, PropertyValue)>) {
        let mut defs: Vec<u64> = Vec::new();
        if let Some(&t) = self.index.type_of.get(&id) {
            if let Some(Value::List(l)) = self.arg_named(t, "HasPropertySets").as_ref() {
                defs.extend(l.iter().filter_map(|v| v.as_ref()));
            }
        }
        if self.is_type_object(id) {
            if let Some(Value::List(l)) = self.arg_named(id, "HasPropertySets").as_ref() {
                defs.extend(l.iter().filter_map(|v| v.as_ref()));
            }
        }
        defs.extend(self.index.material_psets.get(&id).into_iter().flatten());
        defs.extend(self.index.psets.get(&id).into_iter().flatten());
        let mut out: Vec<(String, String, PropertyValue)> = Vec::new();
        let mut sets: Vec<String> = Vec::new();
        for d in defs {
            let Some((set, props)) = self.read_property_set(d) else { continue };
            if !sets.contains(&set) {
                sets.push(set.clone());
            }
            for (n, pv) in props {
                if let Some(x) = out.iter_mut().find(|x| x.0 == set && x.1 == n) {
                    x.2 = pv;
                } else {
                    out.push((set.clone(), n, pv));
                }
            }
        }
        (sets, out)
    }

    fn property(&self, id: u64, set: &Val, name: &Val, data_type: Option<&str>, value: Option<&Val>) -> (bool, bool) {
        let mut present = false;
        let mut all = true;
        let (sets, props) = self.properties(id);
        // every set the name matches must have the property
        let mut sets_with: Vec<&str> = Vec::new();
        for (s, n, pv) in &props {
            if !set.matches_name(s) || !name.matches_name(n) {
                continue;
            }
            let pv = pv.clone();
            let of_type = |t: &TypedValue| data_type.is_none_or(|d| t.ty.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(d)));
            let has = |t: &TypedValue| matches!(t.state, ValueState::Is(_) | ValueState::Other | ValueState::UnknownUnit(_));
            match pv {
                PropertyValue::List(vals) => {
                    if !vals.iter().any(|t| !matches!(t.state, ValueState::Absent | ValueState::Empty)) {
                        continue;
                    }
                    present = true;
                    sets_with.push(s);
                    let typed: Vec<&TypedValue> = vals.iter().filter(|t| has(t) && of_type(t)).collect();
                    let pass = !typed.is_empty()
                        && match value {
                            None => true,
                            Some(v) if v.is_range() => typed.iter().all(|t| self.matches(&t.state, v)),
                            Some(v) => typed.iter().any(|t| self.matches(&t.state, v)),
                        };
                    all &= pass;
                }
                PropertyValue::Bounded { lower, upper, set } => {
                    let vals = [&lower, &upper, &set];
                    if !vals.iter().any(|t| has(t)) {
                        continue;
                    }
                    present = true;
                    sets_with.push(s);
                    let typed: Vec<&TypedValue> = vals.into_iter().filter(|t| has(t) && of_type(t)).collect();
                    let pass = !typed.is_empty()
                        && match value {
                            None => true,
                            // a range: both bounds given, and within it
                            Some(v) if v.is_range() => [&lower, &upper].iter().all(|t| self.matches(&t.state, v)),
                            Some(v) => typed.iter().any(|t| self.matches(&t.state, v)),
                        };
                    all &= pass;
                }
            }
        }
        let every_set = sets.iter().filter(|s| set.matches_name(s)).all(|s| sets_with.contains(&s.as_str()));
        (present, present && all && every_set)
    }

    // ------------------------------------------------------------ classification

    /// `(system, code)` of an associated classification or reference.
    fn class_entry(&self, id: u64) -> (Option<String>, Option<String>) {
        let mut code = None;
        let mut cur = id;
        for depth in 0..MAX_DEPTH {
            let ty = self.ty(cur);
            if ty == "IFCCLASSIFICATION" {
                return (self.text_named(cur, "Name"), code);
            }
            if ty != "IFCCLASSIFICATIONREFERENCE" {
                break;
            }
            if depth == 0 {
                code = self.text_named(cur, "Identification").or_else(|| self.text_named(cur, "ItemReference"));
            }
            match self.arg_named(cur, "ReferencedSource").and_then(|v| v.as_ref()) {
                Some(n) => cur = n,
                None => break,
            }
        }
        (None, code)
    }

    fn classifications(&self, id: u64) -> Vec<(Option<String>, Option<String>)> {
        let own: Vec<_> = self.index.classes.get(&id).into_iter().flatten().map(|c| self.class_entry(*c)).collect();
        let mut out = own.clone();
        if let Some(t) = self.index.type_of.get(&id) {
            for c in self.index.classes.get(t).into_iter().flatten() {
                let e = self.class_entry(*c);
                // the occurrence's classification of a system overrides its type's
                if !own.iter().any(|o| o.0 == e.0) {
                    out.push(e);
                }
            }
        }
        out
    }

    fn classification(&self, id: u64, system: Option<&Val>, value: Option<&Val>) -> (bool, bool) {
        let all = self.classifications(id);
        let sys_ok = |s: &Option<String>| system.is_none_or(|v| s.as_deref().is_some_and(|s| v.matches_name(s)));
        // optional: any classification at all must then match
        let present = !all.is_empty();
        let ok = all.iter().any(|(s, c)| sys_ok(s) && value.is_none_or(|v| c.as_deref().is_some_and(|c| v.matches_name(c))));
        (present, ok)
    }

    // ------------------------------------------------------------ material

    /// Names and categories of a material definition and of what it is made of.
    fn material_names(&self, id: u64, out: &mut Vec<String>, depth: usize) {
        if depth > 8 {
            return;
        }
        let ty = self.ty(id).to_string();
        for n in ["Name", "LayerSetName", "Category"] {
            if let Some(s) = self.text_named(id, n) {
                if !out.contains(&s) {
                    out.push(s);
                }
            }
        }
        for n in ["Material", "Materials", "MaterialLayers", "ForLayerSet", "MaterialProfiles", "ForProfileSet", "ForProfileEndSet", "MaterialConstituents"] {
            if self.schema.position(&ty, n).is_none() {
                continue;
            }
            let v = self.arg_named(id, n);
            let ids: Vec<u64> = match &v {
                Some(Value::List(_)) => v.as_ref().map(|v| v.as_refs()).unwrap_or_default(),
                Some(v) => v.as_ref().into_iter().collect(),
                None => Vec::new(),
            };
            for i in ids {
                self.material_names(i, out, depth + 1);
            }
        }
    }

    fn material(&self, id: u64, value: Option<&Val>) -> (bool, bool) {
        let sel = self.index.material.get(&id).or_else(|| self.index.type_of.get(&id).and_then(|t| self.index.material.get(t)));
        let Some(&sel) = sel else { return (false, false) };
        let mut names = Vec::new();
        self.material_names(sel, &mut names, 0);
        let ok = match value {
            None => true,
            Some(v) => names.iter().any(|n| v.matches_name(n)),
        };
        (true, ok)
    }

    // ------------------------------------------------------------ partOf

    /// The wholes `id` is directly part of through `rel` (`None`: any).
    fn wholes(&self, id: u64, rel: Option<&str>) -> Vec<u64> {
        let one = |m: &FxMap<u64, u64>| m.get(&id).copied().into_iter().collect::<Vec<_>>();
        match rel {
            Some("IFCRELAGGREGATES") => one(&self.index.aggregate),
            Some("IFCRELNESTS") => one(&self.index.nest),
            Some("IFCRELASSIGNSTOGROUP") => self.index.groups.get(&id).cloned().unwrap_or_default(),
            Some("IFCRELCONTAINEDINSPATIALSTRUCTURE") => {
                // the container (of the element, or of the whole it is part of:
                // a curtain wall panel, a port), then the spatial structure above it
                let ty = self.ty(id);
                if self.schema.is_a(ty, "IFCSPATIALELEMENT") || self.schema.is_a(ty, "IFCSPATIALSTRUCTUREELEMENT") {
                    return self.index.contained.get(&id).or_else(|| self.index.aggregate.get(&id)).copied().into_iter().collect();
                }
                let mut x = id;
                for _ in 0..MAX_DEPTH {
                    if let Some(&c) = self.index.contained.get(&x) {
                        return vec![c];
                    }
                    match self.index.aggregate.get(&x).or_else(|| self.index.nest.get(&x)) {
                        Some(&w) => x = w,
                        None => break,
                    }
                }
                Vec::new()
            }
            Some(_) => {
                // voids and fills: a door is part of its opening, an opening of its wall
                let mut v = one(&self.index.filled);
                v.extend(one(&self.index.void_host));
                v
            }
            None => {
                let mut v = Vec::new();
                for m in [&self.index.aggregate, &self.index.nest, &self.index.contained, &self.index.filled, &self.index.void_host] {
                    v.extend(m.get(&id).copied());
                }
                v.extend(self.index.groups.get(&id).into_iter().flatten());
                v
            }
        }
    }

    fn part_of(&self, id: u64, rel: Option<&str>, whole: &EntitySpec) -> (bool, bool) {
        let mut seen: Vec<u64> = vec![id];
        let mut todo = self.wholes(id, rel);
        let present = !todo.is_empty();
        while let Some(w) = todo.pop() {
            if seen.contains(&w) || seen.len() > 4 * MAX_DEPTH {
                continue;
            }
            seen.push(w);
            if self.entity(w, whole) {
                return (true, true);
            }
            todo.extend(self.wholes(w, rel));
        }
        (present, false)
    }
}
