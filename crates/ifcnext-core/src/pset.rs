//! Reading property sets and element quantities, shared by
//! [`crate::meta::properties_json`] and the `Pset.Property` fields of
//! [`crate::query::Record`] so that both see the same properties and values.
//!
//! Rules:
//! * `IfcPropertySet` lists its properties at attribute 4,
//!   `IfcElementQuantity` its quantities at attribute 5; other types are
//!   not property sets.
//! * A set without a name is kept under the name `""`.
//! * Single and enumerated values are read from attribute 2, a list with a
//!   single item standing for that item; list values from attribute 2;
//!   bounded values from attributes 2 (upper), 3 (lower) and 5 (set point,
//!   kept only when it has a value); quantities
//!   (`IfcQuantity*`) from attribute 3; the two columns of a table value; a
//!   reference value as the entity it names (`#12`).
//! * The predefined sets (`IfcDoorLiningProperties`, `IfcWindowPanelProperties`,
//!   ...) are sets too: their attributes with a value are the properties. One
//!   without a name is called after its type.
//! * The properties of a material are sets too: `IfcMaterialProperties` (IFC4),
//!   and in IFC2X3 `IfcExtendedMaterialProperties` and, called after their type,
//!   `IfcGeneralMaterialProperties` and `IfcMechanicalMaterialProperties`.
//! * An unknown logical (`.U.` / `.UNKNOWN.`) reads as the text `UNKNOWN`.
//! * Later sets override earlier ones property by property (occurrence over
//!   type), keeping the order in which sets and properties first appear.

use crate::units::{own_unit, quantity_unit_type, value_unit_type, UnitOf};
use crate::{attr, Model, Value};

/// The value of one property.
pub(crate) enum PropValue<'a> {
    /// A single value.
    One(Value<'a>),
    /// `IfcPropertyBoundedValue`: upper and lower bound, and the set point.
    Bounded { upper: Option<Value<'a>>, lower: Option<Value<'a>>, set_point: Option<Value<'a>> },
    /// `IfcPropertyTableValue`: the defining values and the values defined by them.
    Table { defining: Option<Value<'a>>, defined: Option<Value<'a>> },
}

impl<'a> PropValue<'a> {
    /// As JSON, each value written by `json`. A bounded value is
    /// `{"upper":3,"lower":1,"set_point":2}` (a missing bound is null, a missing
    /// set point is left out), a table `{"defining":[1,2],"defined":[3,4]}`.
    pub(crate) fn to_json(&self, json: impl Fn(&Value<'a>) -> String) -> String {
        let or_null = |v: &Option<Value<'a>>| v.as_ref().map_or("null".into(), &json);
        match self {
            PropValue::One(v) => json(v),
            PropValue::Bounded { upper, lower, set_point } => {
                let set_point = set_point.as_ref().map(|v| format!(",\"set_point\":{}", json(v))).unwrap_or_default();
                format!("{{\"upper\":{},\"lower\":{}{set_point}}}", or_null(upper), or_null(lower))
            }
            PropValue::Table { defining, defined } => format!("{{\"defining\":{},\"defined\":{}}}", or_null(defining), or_null(defined)),
        }
    }
    /// Whether there is no value: nothing, or a blank text.
    pub(crate) fn is_blank(&self) -> bool {
        fn blank(v: &Value) -> bool {
            match v {
                Value::Null | Value::Derived => true,
                Value::Typed(_, inner) => blank(inner),
                Value::List(items) => items.iter().all(blank),
                v => v.as_str().is_some_and(|s| s.trim().is_empty()),
            }
        }
        let blank_or_none = |v: &Option<Value>| v.as_ref().is_none_or(blank);
        match self {
            PropValue::One(v) => blank(v),
            PropValue::Bounded { upper, lower, set_point } => [upper, lower, set_point].into_iter().all(blank_or_none),
            PropValue::Table { defining, defined } => [defining, defined].into_iter().all(blank_or_none),
        }
    }

    /// The value with every number in it changed by `f`.
    pub(crate) fn map_numbers(self, f: &impl Fn(f64) -> f64) -> PropValue<'a> {
        fn map<'a>(v: Value<'a>, f: &impl Fn(f64) -> f64) -> Value<'a> {
            match v {
                Value::Real(x) => Value::Real(f(x)),
                Value::Int(i) => Value::Real(f(i as f64)),
                Value::List(items) => Value::List(items.into_iter().map(|v| map(v, f)).collect()),
                Value::Typed(ty, inner) => Value::Typed(ty, Box::new(map(*inner, f))),
                v => v,
            }
        }
        match self {
            PropValue::One(v) => PropValue::One(map(v, f)),
            PropValue::Bounded { upper, lower, set_point } => PropValue::Bounded { upper: upper.map(|v| map(v, f)), lower: lower.map(|v| map(v, f)), set_point: set_point.map(|v| map(v, f)) },
            // its columns have units of their own
            table @ PropValue::Table { .. } => table,
        }
    }
}

/// One property set or element quantity.
pub(crate) struct PsetView<'a> {
    /// Set name (`""` when unset).
    pub name: String,
    /// `(property name, value, where its unit comes from)` in file order.
    pub props: Vec<(String, PropValue<'a>, UnitOf)>,
}

/// Properties of `id` grouped by set: `(set name, [(property, value)])`.
pub(crate) type PropSets<V> = Vec<(String, Vec<(String, V)>)>;

/// The sets of object `id`: those `index` ([`crate::meta::pset_index`]) lists,
/// or a type object's own (its HasPropertySets), which no relationship attaches.
pub(crate) fn sets_of(m: &Model, index: &crate::FxMap<u64, Vec<u64>>, id: u64) -> Vec<u64> {
    if let Some(sets) = index.get(&id) {
        return sets.clone();
    }
    match m.get(id) {
        Some(e) if crate::query::is_type_object(e.type_name()) => e.args().ok().and_then(|a| a.get(attr::TYPE_PSETS).map(|v| v.as_refs())).unwrap_or_default(),
        _ => vec![],
    }
}

/// Move attribute `i` out of `a`.
fn take<'a>(a: &mut [Value<'a>], i: usize) -> Option<Value<'a>> {
    a.get_mut(i).map(|v| std::mem::replace(v, Value::Null))
}

/// Read the property set or element quantity `id`; `None` if it is neither
/// or cannot be decoded.
pub(crate) fn read_pset(m: &Model, id: u64) -> Option<PsetView<'_>> {
    let e = m.get(id)?;
    let a = e.args().ok()?;
    if let Some((ty, names)) = predefined(e.type_name()) {
        return Some(predefined_set(ty, names, &a));
    }
    let (name_at, list) = match e.type_name() {
        "IFCPROPERTYSET" => (attr::NAME, a.get(attr::PSET_PROPS)),
        "IFCELEMENTQUANTITY" => (attr::NAME, a.get(attr::QTO_QUANTITIES)),
        // Name, Description, Properties, Material
        "IFCMATERIALPROPERTIES" => (0, a.get(2)),
        // Material, ExtendedProperties, Description, Name
        "IFCEXTENDEDMATERIALPROPERTIES" => (3, a.get(1)),
        "IFCGENERALMATERIALPROPERTIES" => return Some(material_set("IfcGeneralMaterialProperties", &GENERAL_MATERIAL, &a)),
        "IFCMECHANICALMATERIALPROPERTIES" => return Some(material_set("IfcMechanicalMaterialProperties", &MECHANICAL_MATERIAL, &a)),
        _ => return None,
    };
    let list = list?;
    let name = attr::text(&a, name_at).unwrap_or_default();
    let mut props = Vec::new();
    let mut walk = Walk { ancestors: Vec::new(), budget: MAX_ENTRIES_PER_SET, truncated: false };
    read_props(m, &list.as_refs(), "", &mut walk, &mut props);
    if walk.truncated {
        log::warn!("#{id}: property set with more than {MAX_ENTRIES_PER_SET} properties (complex ones included), the rest are skipped");
    }
    Some(PsetView { name, props })
}

/// The property sets of materials, and the attribute that names the material.
pub(crate) const MATERIAL_PROPERTIES: [(&str, usize); 4] =
    [("IFCGENERALMATERIALPROPERTIES", 0), ("IFCMECHANICALMATERIALPROPERTIES", 0), ("IFCEXTENDEDMATERIALPROPERTIES", 0), ("IFCMATERIALPROPERTIES", 3)];

/// Attributes of `IfcGeneralMaterialProperties` after its material, with their unit.
const GENERAL_MATERIAL: [(&str, &str); 3] = [("MolecularWeight", "MOLECULARWEIGHTUNIT"), ("Porosity", ""), ("MassDensity", "MASSDENSITYUNIT")];
/// The same of `IfcMechanicalMaterialProperties`.
const MECHANICAL_MATERIAL: [(&str, &str); 5] = [
    ("DynamicViscosity", "DYNAMICVISCOSITYUNIT"),
    ("YoungModulus", "MODULUSOFELASTICITYUNIT"),
    ("ShearModulus", "MODULUSOFELASTICITYUNIT"),
    ("PoissonRatio", ""),
    ("ThermalExpansionCoefficient", "THERMALEXPANSIONCOEFFICIENTUNIT"),
];

/// The set called `name` whose properties are the attributes `names`.
fn material_set<'a>(name: &str, names: &[(&str, &str)], a: &[Value<'a>]) -> PsetView<'a> {
    let given = names.iter().zip(a.iter().skip(1)).filter(|(_, v)| !v.is_null());
    let unit = |u: &str| if u.is_empty() { UnitOf::None } else { UnitOf::Type(u.into()) };
    PsetView { name: name.into(), props: given.map(|((n, u), v)| (n.to_string(), PropValue::One(v.clone()), unit(u))).collect() }
}

/// The types [`predefined`] knows.
pub(crate) const PREDEFINED: [&str; 6] =
    ["IFCDOORLININGPROPERTIES", "IFCDOORPANELPROPERTIES", "IFCWINDOWLININGPROPERTIES", "IFCWINDOWPANELPROPERTIES", "IFCPERMEABLECOVERINGPROPERTIES", "IFCREINFORCEMENTDEFINITIONPROPERTIES"];

/// The name of the predefined property set type `ty` and its own attributes:
/// they begin after those of `IfcRoot`. A `*` marks a length.
fn predefined(ty: &str) -> Option<(&'static str, &'static [&'static str])> {
    Some(match ty {
        "IFCDOORLININGPROPERTIES" => (
            "IfcDoorLiningProperties",
            &[
                "*LiningDepth",
                "*LiningThickness",
                "*ThresholdDepth",
                "*ThresholdThickness",
                "*TransomThickness",
                "*TransomOffset",
                "*LiningOffset",
                "*ThresholdOffset",
                "*CasingThickness",
                "*CasingDepth",
                "ShapeAspectStyle",
                "*LiningToPanelOffsetX",
                "*LiningToPanelOffsetY",
            ],
        ),
        "IFCDOORPANELPROPERTIES" => ("IfcDoorPanelProperties", &["*PanelDepth", "PanelOperation", "PanelWidth", "PanelPosition", "ShapeAspectStyle"]),
        "IFCWINDOWLININGPROPERTIES" => (
            "IfcWindowLiningProperties",
            &[
                "*LiningDepth",
                "*LiningThickness",
                "*TransomThickness",
                "*MullionThickness",
                "FirstTransomOffset",
                "SecondTransomOffset",
                "FirstMullionOffset",
                "SecondMullionOffset",
                "ShapeAspectStyle",
                "*LiningOffset",
                "*LiningToPanelOffsetX",
                "*LiningToPanelOffsetY",
            ],
        ),
        "IFCWINDOWPANELPROPERTIES" => ("IfcWindowPanelProperties", &["OperationType", "PanelPosition", "*FrameDepth", "*FrameThickness", "ShapeAspectStyle"]),
        "IFCPERMEABLECOVERINGPROPERTIES" => ("IfcPermeableCoveringProperties", &["OperationType", "PanelPosition", "*FrameDepth", "*FrameThickness", "ShapeAspectStyle"]),
        "IFCREINFORCEMENTDEFINITIONPROPERTIES" => ("IfcReinforcementDefinitionProperties", &["DefinitionType", "ReinforcementSectionDefinitions"]),
        _ => return None,
    })
}

/// The predefined set with arguments `a`, of the type `ty` with the attributes `names`.
fn predefined_set<'a>(ty: &str, names: &[&str], a: &[Value<'a>]) -> PsetView<'a> {
    let given = names.iter().zip(a.iter().skip(attr::ROOT_ATTRIBUTES)).filter(|(_, v)| !v.is_null());
    let props: Vec<_> = given
        .map(|(n, v)| match n.strip_prefix('*') {
            Some(length) => (length.to_string(), PropValue::One(v.clone()), UnitOf::Type("LENGTHUNIT".into())),
            None => (n.to_string(), PropValue::One(v.clone()), UnitOf::None),
        })
        .collect();
    let name = attr::text(a, attr::NAME).filter(|n| !n.is_empty()).unwrap_or_else(|| {
        // a door may have one for each of its panels
        let panel = names.iter().position(|n| *n == "PanelPosition").and_then(|i| a.get(attr::ROOT_ATTRIBUTES + i)?.as_enum());
        panel.map_or_else(|| ty.to_string(), |p| format!("{ty} {p}"))
    });
    PsetView { name, props }
}

/// Deepest nesting of complex properties / quantities that is flattened.
const MAX_COMPLEX_DEPTH: usize = 4;

/// Most property / quantity references read for one set (complex parts
/// included): a hostile file sharing complex properties many times over
/// cannot make one set expensive.
const MAX_ENTRIES_PER_SET: usize = 10_000;

/// State of one [`read_props`] walk.
struct Walk {
    /// The complex properties enclosing the current level: one containing
    /// itself (directly or not) is not entered again.
    ancestors: Vec<u64>,
    /// References still allowed to be read.
    budget: usize,
    /// Set when the budget ran out.
    truncated: bool,
}

/// Read the properties (or quantities) `refs` into `props`, complex ones
/// flattened: their parts are named `"<complex name>: <part name>"`.
fn read_props<'a>(m: &'a Model, refs: &[u64], prefix: &str, walk: &mut Walk, props: &mut Vec<(String, PropValue<'a>, UnitOf)>) {
    for &p in refs {
        if walk.budget == 0 {
            walk.truncated = true;
            return;
        }
        walk.budget -= 1;
        let Some(pe) = m.get(p) else { continue };
        let Ok(mut pa) = pe.args() else { continue };
        let pname = attr::text(&pa, attr::PROP_NAME).unwrap_or_default();
        let pname = if prefix.is_empty() { pname } else { format!("{prefix}: {pname}") };
        // a complex property or quantity (a material layer's quantities): its parts, named after it
        let parts_at = match pe.type_name() {
            "IFCCOMPLEXPROPERTY" => Some(3),
            "IFCPHYSICALCOMPLEXQUANTITY" => Some(2),
            _ => None,
        };
        if let Some(i) = parts_at {
            if walk.ancestors.len() < MAX_COMPLEX_DEPTH && !walk.ancestors.contains(&p) {
                let parts = pa.get(i).map(|v| v.as_refs()).unwrap_or_default();
                walk.ancestors.push(p);
                read_props(m, &parts, &pname, walk, props);
                walk.ancestors.pop();
            }
            continue;
        }
        let unit = unit_of(m, pe.type_name(), &pa);
        if let Some(value) = take_value(pe.type_name(), &mut pa) {
            props.push((pname, value, unit));
        }
    }
}

/// Where the unit of a property or quantity of type `ty` comes from: named on
/// it (its Unit attribute), else the kind of the value.
fn unit_of(m: &Model, ty: &str, a: &[Value]) -> UnitOf {
    match own_unit(m, ty, a) {
        Some(id) => UnitOf::Explicit(id),
        // the two columns of a table measure different things: no one unit is right for both
        None if ty == "IFCPROPERTYTABLEVALUE" => UnitOf::None,
        None if ty.starts_with("IFCQUANTITY") => quantity_unit_type(ty).map_or(UnitOf::None, |t| UnitOf::Type(t.into())),
        None => [attr::PROP_VALUE, attr::BOUNDED_LOWER, attr::BOUNDED_SET_POINT]
            .iter()
            .filter(|&&i| ty == "IFCPROPERTYBOUNDEDVALUE" || i == attr::PROP_VALUE)
            .find_map(|&i| a.get(i).and_then(value_unit_type))
            .map_or(UnitOf::None, UnitOf::Type),
    }
}

/// Move the value out of the attributes of a property or quantity of type
/// `ty`; `None` for a kind that is not read.
fn take_value<'a>(ty: &str, a: &mut [Value<'a>]) -> Option<PropValue<'a>> {
    match ty {
        "IFCPROPERTYSINGLEVALUE" | "IFCPROPERTYENUMERATEDVALUE" => take(a, attr::PROP_VALUE).map(|v| match v.as_list() {
            Some([one]) => PropValue::One(one.clone()),
            _ => PropValue::One(v),
        }),
        "IFCPROPERTYLISTVALUE" => take(a, attr::PROP_VALUE).map(PropValue::One),
        "IFCPROPERTYBOUNDEDVALUE" => Some(PropValue::Bounded {
            upper: take(a, attr::BOUNDED_UPPER),
            lower: take(a, attr::BOUNDED_LOWER),
            set_point: take(a, attr::BOUNDED_SET_POINT).filter(|v| !v.is_null()),
        }),
        "IFCPROPERTYTABLEVALUE" => Some(PropValue::Table { defining: take(a, attr::PROP_VALUE), defined: take(a, attr::TABLE_DEFINED) }),
        "IFCPROPERTYREFERENCEVALUE" => take(a, attr::PROP_REFERENCE).map(PropValue::One),
        t if t.starts_with("IFCQUANTITY") => take(a, attr::QUANTITY_VALUE).map(PropValue::One),
        _ => None,
    }
}

/// The properties of the sets `ids` (in order), each value converted with
/// `conv`, merged so that a later set overrides earlier values of the same
/// set and property name.
pub(crate) fn merged<V>(m: &Model, ids: &[u64], mut conv: impl FnMut(PropValue<'_>) -> V) -> PropSets<V> {
    merged_with_units(m, ids, |v, _| conv(v))
}

/// As [`merged`], `conv` also given where each value's unit comes from.
pub(crate) fn merged_with_units<V>(m: &Model, ids: &[u64], mut conv: impl FnMut(PropValue<'_>, UnitOf) -> V) -> PropSets<V> {
    let mut sets: PropSets<V> = Vec::new();
    // per set: property name -> position in it (large sets stay linear)
    let mut index: Vec<crate::FxMap<String, usize>> = Vec::new();
    for &id in ids {
        let Some(view) = read_pset(m, id) else { continue };
        let at = match sets.iter().position(|s| s.0 == view.name) {
            Some(i) => i,
            None => {
                sets.push((view.name, Vec::new()));
                index.push(crate::FxMap::default());
                sets.len() - 1
            }
        };
        let set = &mut sets[at].1;
        let ix = &mut index[at];
        for (k, v, u) in view.props {
            let v = conv(v, u);
            match ix.get(&k) {
                Some(&i) => set[i].1 = v,
                None => {
                    ix.insert(k.clone(), set.len());
                    set.push((k, v));
                }
            }
        }
    }
    sets
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complex_quantities_and_properties_are_flattened() {
        let s = "ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
            #1=IFCQUANTITYLENGTH('Width',$,$,0.5,$);\n\
            #2=IFCPHYSICALCOMPLEXQUANTITY('Air',$,(#1),'Layer',$,$);\n\
            #3=IFCQUANTITYAREA('NetArea',$,$,12.,$);\n\
            #4=IFCELEMENTQUANTITY('q',$,'MaterialLayerQuantities',$,$,(#2,#3));\n\
            #5=IFCPROPERTYSINGLEVALUE('Grade',$,IFCLABEL('C30'),$);\n\
            #6=IFCCOMPLEXPROPERTY('Concrete',$,'Mix',(#5));\n\
            #7=IFCPROPERTYSET('p',$,'Pset_Mix',$,(#6));\n\
            ENDSEC;\nEND-ISO-10303-21;\n";
        let m = Model::from_bytes(s.as_bytes().to_vec()).unwrap();
        let q = read_pset(&m, 4).unwrap();
        let names: Vec<&str> = q.props.iter().map(|p| p.0.as_str()).collect();
        assert_eq!(names, ["Air: Width", "NetArea"]);
        assert!(matches!(q.props[0].2, UnitOf::Type(ref t) if t == "LENGTHUNIT"));
        let p = read_pset(&m, 7).unwrap();
        assert_eq!(p.props[0].0, "Concrete: Grade");
    }

    #[test]
    fn materials_have_properties() {
        let file = |schema: &str, data: &str| Model::from_bytes(format!("ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('{schema}'));\nENDSEC;\nDATA;\n{data}ENDSEC;\nEND-ISO-10303-21;\n").into_bytes()).unwrap();
        let json = |m: &Model| crate::meta::properties_json(m, &crate::meta::pset_index(m), 1);
        let ifc4 = file(
            "IFC4",
            "#1=IFCMATERIAL('Concrete','C30/37','concrete');\n\
             #2=IFCPROPERTYSINGLEVALUE('MassDensity',$,IFCMASSDENSITYMEASURE(2400.),$);\n\
             #3=IFCMATERIALPROPERTIES('Pset_MaterialCommon',$,(#2),#1);\n",
        );
        assert_eq!(json(&ifc4), r#"{"Pset_MaterialCommon":{"MassDensity":2400}}"#);
        assert!(matches!(read_pset(&ifc4, 3).unwrap().props[0].2, UnitOf::Type(ref t) if t == "MASSDENSITYUNIT"));
        let ifc2x3 = file(
            "IFC2X3",
            "#1=IFCMATERIAL('Steel');\n\
             #2=IFCGENERALMATERIALPROPERTIES(#1,$,$,7850.);\n\
             #3=IFCMECHANICALMATERIALPROPERTIES(#1,$,2.1E11,$,0.3,$);\n\
             #4=IFCPROPERTYSINGLEVALUE('Grade',$,IFCLABEL('S355'),$);\n\
             #5=IFCEXTENDEDMATERIALPROPERTIES(#1,(#4),$,'Order');\n",
        );
        assert_eq!(
            json(&ifc2x3),
            r#"{"IfcGeneralMaterialProperties":{"MassDensity":7850},"IfcMechanicalMaterialProperties":{"YoungModulus":210000000000,"PoissonRatio":0.3},"Order":{"Grade":"S355"}}"#
        );
    }

    #[test]
    fn hostile_complex_properties_stay_cheap() {
        let x40 = |r: &str| vec![r; 40].join(",");
        let s = format!(
            "ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
            #1=IFCPROPERTYSINGLEVALUE('a',$,IFCLABEL('x'),$);\n\
            #2=IFCCOMPLEXPROPERTY('c',$,'u',(#1,{}));\n\
            #3=IFCPROPERTYSET('p',$,'Self',$,(#2));\n\
            #4=IFCCOMPLEXPROPERTY('A',$,'u',(#1,#5));\n\
            #5=IFCCOMPLEXPROPERTY('B',$,'u',(#4));\n\
            #6=IFCPROPERTYSET('p',$,'Cycle',$,(#4));\n\
            #10=IFCCOMPLEXPROPERTY('L1',$,'u',({}));\n\
            #11=IFCCOMPLEXPROPERTY('L2',$,'u',({}));\n\
            #12=IFCCOMPLEXPROPERTY('L3',$,'u',({}));\n\
            #13=IFCCOMPLEXPROPERTY('L4',$,'u',({}));\n\
            #14=IFCPROPERTYSET('p',$,'Wide',$,(#10));\n\
            ENDSEC;\nEND-ISO-10303-21;\n",
            x40("#2"),
            x40("#11"),
            x40("#12"),
            x40("#13"),
            x40("#1")
        );
        let m = Model::from_bytes(s.into_bytes()).unwrap();
        let t = std::time::Instant::now();
        let names = |id| read_pset(&m, id).unwrap().props.into_iter().map(|p| p.0).collect::<Vec<_>>();
        assert_eq!(names(3), ["c: a"], "a complex property holding itself is not entered again");
        assert_eq!(names(6), ["A: a"], "the cycle A -> B -> A is not entered again");
        let wide = names(14);
        assert!(wide.len() <= MAX_ENTRIES_PER_SET && wide.iter().all(|n| n == "L1: L2: L3: L4: a"), "{}", wide.len());
        let merged = merged(&m, &[14, 14], |_| ());
        assert_eq!(merged, [("Wide".to_string(), vec![("L1: L2: L3: L4: a".to_string(), ())])]);
        assert!(t.elapsed().as_secs() < 1, "{:?}", t.elapsed());
    }
}
