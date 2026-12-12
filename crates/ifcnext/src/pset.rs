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
//!   bounded values from attributes 2 (upper) and 3 (lower); quantities
//!   (`IfcQuantity*`) from attribute 3. Other property kinds are skipped.
//! * An unknown logical (`.U.` / `.UNKNOWN.`) reads as `$` (null).
//! * Later sets override earlier ones property by property (occurrence over
//!   type), keeping the order in which sets and properties first appear.

use crate::units::{quantity_unit_type, value_unit_type, UnitOf};
use crate::{attr, Model, Value};

/// The value of one property.
pub(crate) enum PropValue<'a> {
    /// A single value.
    One(Value<'a>),
    /// `IfcPropertyBoundedValue`: upper and lower bound.
    Bounded { upper: Option<Value<'a>>, lower: Option<Value<'a>> },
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

/// An unknown logical reads as null.
fn known(v: Value<'_>) -> Value<'_> {
    match v.as_enum() {
        Some("U" | "UNKNOWN") => Value::Null,
        _ => v,
    }
}

/// Move attribute `i` out of `a`.
fn take<'a>(a: &mut [Value<'a>], i: usize) -> Option<Value<'a>> {
    a.get_mut(i).map(|v| known(std::mem::replace(v, Value::Null)))
}

/// Read the property set or element quantity `id`; `None` if it is neither
/// or cannot be decoded.
pub(crate) fn read_pset(m: &Model, id: u64) -> Option<PsetView<'_>> {
    let e = m.get(id)?;
    let a = e.args().ok()?;
    let list = match e.type_name() {
        "IFCPROPERTYSET" => a.get(attr::PSET_PROPS),
        "IFCELEMENTQUANTITY" => a.get(attr::QTO_QUANTITIES),
        _ => None,
    }?;
    let name = a.get(attr::NAME).and_then(|v| v.as_str()).map(|s| s.into_owned()).unwrap_or_default();
    let mut props = Vec::new();
    read_props(m, &list.as_refs(), "", 0, &mut props);
    Some(PsetView { name, props })
}

/// Read the properties (or quantities) `refs` into `props`, complex ones
/// flattened: their parts are named `"<complex name>: <part name>"`.
fn read_props<'a>(m: &'a Model, refs: &[u64], prefix: &str, depth: usize, props: &mut Vec<(String, PropValue<'a>, UnitOf)>) {
    for &p in refs {
        let Some(pe) = m.get(p) else { continue };
        let Ok(mut pa) = pe.args() else { continue };
        let pname = pa.get(attr::PROP_NAME).and_then(|v| v.as_str()).map(|s| s.into_owned()).unwrap_or_default();
        let pname = if prefix.is_empty() { pname } else { format!("{prefix}: {pname}") };
        // a complex property or quantity (a material layer's quantities): its parts, named after it
        let parts_at = match pe.type_name() {
            "IFCCOMPLEXPROPERTY" => Some(3),
            "IFCPHYSICALCOMPLEXQUANTITY" => Some(2),
            _ => None,
        };
        if let Some(i) = parts_at {
            if depth < 4 {
                let parts = pa.get(i).map(|v| v.as_refs()).unwrap_or_default();
                read_props(m, &parts, &pname, depth + 1, props);
            }
            continue;
        }
        // the unit: named on the property (its Unit attribute), else the kind of the value
        let ty = pe.type_name();
        let unit_at = match ty {
            "IFCPROPERTYSINGLEVALUE" | "IFCPROPERTYLISTVALUE" => Some(3),
            "IFCPROPERTYBOUNDEDVALUE" => Some(4),
            t if t.starts_with("IFCQUANTITY") => Some(2),
            _ => None,
        };
        let unit = match unit_at.and_then(|i| pa.get(i)).and_then(|v| v.as_ref()) {
            Some(id) => UnitOf::Explicit(id),
            None if ty.starts_with("IFCQUANTITY") => quantity_unit_type(ty).map_or(UnitOf::None, |t| UnitOf::Type(t.into())),
            None => [attr::PROP_VALUE, attr::BOUNDED_LOWER]
                .iter()
                .filter(|&&i| ty == "IFCPROPERTYBOUNDEDVALUE" || i == attr::PROP_VALUE)
                .find_map(|&i| pa.get(i).and_then(value_unit_type))
                .map_or(UnitOf::None, UnitOf::Type),
        };
        let val = match pe.type_name() {
            "IFCPROPERTYSINGLEVALUE" | "IFCPROPERTYENUMERATEDVALUE" => take(&mut pa, attr::PROP_VALUE).map(|v| match v.as_list() {
                Some([one]) => PropValue::One(known(one.clone())),
                _ => PropValue::One(v),
            }),
            "IFCPROPERTYLISTVALUE" => take(&mut pa, attr::PROP_VALUE).map(PropValue::One),
            "IFCPROPERTYBOUNDEDVALUE" => Some(PropValue::Bounded { upper: take(&mut pa, attr::BOUNDED_UPPER), lower: take(&mut pa, attr::BOUNDED_LOWER) }),
            t if t.starts_with("IFCQUANTITY") => take(&mut pa, attr::QUANTITY_VALUE).map(PropValue::One),
            _ => None,
        };
        if let Some(v) = val {
            props.push((pname, v, unit));
        }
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
    for &id in ids {
        let Some(view) = read_pset(m, id) else { continue };
        let at = match sets.iter().position(|s| s.0 == view.name) {
            Some(i) => i,
            None => {
                sets.push((view.name, Vec::new()));
                sets.len() - 1
            }
        };
        let set = &mut sets[at].1;
        for (k, v, u) in view.props {
            let v = conv(v, u);
            match set.iter_mut().find(|x| x.0 == k) {
                Some(x) => x.1 = v,
                None => set.push((k, v)),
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
}
