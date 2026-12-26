//! Unit symbols for property values: `mm`, `m²`, `kg`, `W/(m²·K)`, ..
//!
//! A value's unit is, in order: the unit given on the property or quantity
//! itself (`Unit` attribute), else the project's unit for its kind: the kind of
//! a typed value (`IFCLENGTHMEASURE(3000.)` is a length) or of a quantity
//! (`IfcQuantityArea` is an area). Values without a kind (labels, counts,
//! ratios, booleans) have no unit.

use crate::{attr, FxMap, Model, Value};

/// The project's units: unit type (`LENGTHUNIT`) → symbol (`mm`).
#[derive(Clone, Debug, Default)]
pub struct Units {
    by_type: FxMap<String, String>,
    si: FxMap<String, SiScale>,
    /// What the unit of type [`USERDEFINED`] is made of.
    userdefined: Option<Parts>,
}

/// The unit type of a derived unit of a kind that IFC has no name for.
const USERDEFINED: &str = "USERDEFINED";

/// The unit types a derived unit is made of, with their exponents.
type Parts = std::collections::BTreeMap<String, i64>;

/// How a value in some unit becomes one in the SI unit of its kind (metre,
/// kilogram, second, kelvin, pascal, ..): `(value - offset) * factor`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SiScale {
    /// SI units in one unit: 0.001 for a millimetre.
    pub factor: f64,
    /// The value of the unit at zero of the SI unit: -273.15 for °C, else 0.
    pub offset: f64,
}

impl SiScale {
    /// `value`, in this unit, in SI units.
    pub fn to_si(self, value: f64) -> f64 {
        (value - self.offset) * self.factor
    }

    /// `value`, in this unit, in the unit `to` of the same kind.
    pub fn convert(self, value: f64, to: SiScale) -> f64 {
        // metres to millimetres is 1000, not 1 / 0.001 with its rounding
        let (ratio, inverse) = (self.factor / to.factor, to.factor / self.factor);
        let whole = |x: f64| (x >= 1.0 && (x / x.round() - 1.0).abs() < 1e-12).then(|| x.round());
        let x = value - self.offset;
        let x = match (whole(ratio), whole(inverse)) {
            (Some(r), _) => x * r,
            (None, Some(i)) => x / i,
            (None, None) => x * ratio,
        };
        x + to.offset
    }
}

/// Most units that may be defined one by the other (a foot of twelve inches
/// of 25.4 millimetres is 2): beyond it they define themselves.
pub(crate) const MAX_UNIT_CHAIN: usize = 32;

/// Where the unit of one property value comes from.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum UnitOf {
    /// No unit (text, count, ratio, ..).
    None,
    /// The project's unit of this type (`LENGTHUNIT`).
    Type(String),
    /// A unit entity named on the property (`#id`).
    Explicit(u64),
}

impl Units {
    /// Read the unit assignment of the (first) project, or the first
    /// `IfcUnitAssignment` in the file.
    pub fn of(m: &Model) -> Units {
        let assignment = m
            .by_type("IFCPROJECT")
            .next()
            .and_then(|p| p.args().ok()?.get(8)?.as_ref())
            .or_else(|| m.by_type("IFCUNITASSIGNMENT").next().map(|e| e.id()));
        Units::of_assignment(m, assignment)
    }

    /// The units an `IfcUnitAssignment` lists.
    fn of_assignment(m: &Model, assignment: Option<u64>) -> Units {
        let mut by_type: FxMap<String, String> = FxMap::default();
        let mut si = FxMap::default();
        let mut userdefined = None;
        if let Some(a) = assignment.and_then(|id| m.get(id)).filter(|e| e.is("IFCUNITASSIGNMENT")) {
            if let Some(list) = a.args().ok().and_then(|a| a.first().map(|v| v.as_refs())) {
                for id in list {
                    if let Some((t, s)) = named_unit(m, id) {
                        // the first unit of a type counts
                        by_type.entry(t).or_insert_with_key(|t| {
                            si.extend(si_scale(m, id).map(|scale| (t.clone(), scale)));
                            if t == USERDEFINED {
                                userdefined = parts(m, id);
                            }
                            s
                        });
                    }
                }
            }
        }
        Units { by_type, si, userdefined }
    }

    /// The symbol of a unit type (`LENGTHUNIT` → `mm`).
    pub fn symbol(&self, unit_type: &str) -> Option<&str> {
        self.by_type.get(unit_type).map(String::as_str)
    }

    /// How values in the project's unit of a type become SI; `None` when the
    /// project has no such unit, or the file does not say what it is worth.
    pub fn si_scale(&self, unit_type: &str) -> Option<SiScale> {
        self.si.get(unit_type).copied()
    }

    /// `value`, in the unit entity `own`, in the project's unit of the same kind
    /// (the SI unit when the project has none). `None` when the file does not say
    /// what one of the two units is worth.
    pub fn in_project_unit(&self, m: &Model, own: u64, value: f64) -> Option<f64> {
        let (from, to, _) = self.shown(m, own)?;
        Some(from.convert(value, to))
    }

    /// The value in the unit entity `own` that [`Units::in_project_unit`] gives `value` for.
    pub fn from_project_unit(&self, m: &Model, own: u64, value: f64) -> Option<f64> {
        let (own, project, _) = self.shown(m, own)?;
        // the digits that the conversion adds are not given ones
        if own == project { Some(value) } else { format!("{:.14e}", project.convert(value, own)).parse().ok() }
    }

    /// How values in the unit entity `own` are shown next to those without a unit
    /// of their own, so that they can be compared and added: the unit, the one of
    /// the project for the same kind (the SI unit when it has none), and its symbol.
    /// `None` when the file does not say what one of the two is worth.
    pub(crate) fn shown(&self, m: &Model, own: u64) -> Option<(SiScale, SiScale, String)> {
        let (unit_type, _) = named_unit(m, own)?;
        // .USERDEFINED. says nothing about the kind: kg/m² and g/m³ may both be it
        let same_kind = unit_type != USERDEFINED || (self.userdefined.is_some() && self.userdefined == parts(m, own));
        let (scale, symbol) = match self.symbol(&unit_type).filter(|_| same_kind) {
            Some(symbol) => (self.si_scale(&unit_type)?, symbol.to_string()),
            None => (SiScale { factor: 1.0, offset: 0.0 }, si_symbol(m, own)?),
        };
        Some((si_scale(m, own)?, scale, symbol))
    }

    /// The symbol of the unit a record gives a value in: see [`Units::shown`], or the
    /// value's own when it cannot be converted (dollars in a project with euros).
    pub(crate) fn resolve_shown(&self, m: &Model, u: &UnitOf) -> Option<String> {
        match u {
            UnitOf::Explicit(own) => self.shown(m, *own).map(|(_, _, symbol)| symbol).or_else(|| unit_symbol(m, *own)),
            u => self.resolve(m, u),
        }
    }

    /// Whether values in the unit entity `own` stay in it, and it is not the one of the project.
    pub(crate) fn stays_apart(&self, m: &Model, own: u64) -> bool {
        self.shown(m, own).is_none() && named_unit(m, own).is_some_and(|(unit_type, symbol)| unit_type == USERDEFINED || self.symbol(&unit_type) != Some(symbol.as_str()))
    }

    /// Every unit type of the project with its symbol.
    pub fn all(&self) -> impl Iterator<Item = (&str, &str)> {
        self.by_type.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// The symbol a value's unit resolves to.
    pub(crate) fn resolve(&self, m: &Model, u: &UnitOf) -> Option<String> {
        match u {
            UnitOf::None => None,
            UnitOf::Type(t) => self.symbol(t).map(str::to_string),
            UnitOf::Explicit(id) => unit_symbol(m, *id),
        }
    }
}

/// The unit type a typed value measures: `IFCLENGTHMEASURE` → `LENGTHUNIT`,
/// `IFCPOSITIVELENGTHMEASURE` → `LENGTHUNIT`; `None` for values without units.
pub fn measure_unit_type(measure: &str) -> Option<String> {
    let m = measure.to_ascii_uppercase();
    let core = m.strip_prefix("IFC")?.strip_suffix("MEASURE")?;
    let core = core.strip_prefix("POSITIVE").or_else(|| core.strip_prefix("NONNEGATIVE")).unwrap_or(core);
    match core {
        "" | "COUNT" | "RATIO" | "NORMALISEDRATIO" | "PARAMETERVALUE" | "CONTEXTDEPENDENT" | "NUMERIC" | "DESCRIPTIVE" | "COMPLEXNUMBER" => None,
        "MONETARY" => Some("MONETARYUNIT".into()),
        // IFC names a few kinds differently in measures and unit types
        "MASSDENSITY" => Some("MASSDENSITYUNIT".into()),
        "THERMODYNAMICTEMPERATURE" => Some("THERMODYNAMICTEMPERATUREUNIT".into()),
        "THERMALCONDUCTIVITY" => Some("THERMALCONDUCTANCEUNIT".into()),
        "SECTIONALAREAINTEGRAL" => Some("SECTIONAREAINTEGRALUNIT".into()),
        c => Some(format!("{c}UNIT")),
    }
}

/// The unit type of a value: of the value itself when typed, else of the
/// first typed item of a list.
pub(crate) fn value_unit_type(v: &Value) -> Option<String> {
    match v {
        Value::Typed(..) => measure_unit_type(v.type_name()?),
        Value::List(items) => items.iter().find_map(value_unit_type),
        _ => None,
    }
}

/// The unit entity named on a property or quantity of type `ty` with the
/// attributes `a` (its `Unit`), the unit that its numbers are in. An enumerated
/// value has the one of its `IfcPropertyEnumeration`. A table value has two, one
/// for each column: not given here.
pub fn own_unit(m: &Model, ty: &str, a: &[Value]) -> Option<u64> {
    let at = match ty {
        "IFCPROPERTYSINGLEVALUE" | "IFCPROPERTYLISTVALUE" => 3,
        "IFCPROPERTYBOUNDEDVALUE" => 4,
        "IFCPROPERTYENUMERATEDVALUE" => return m.get(a.get(3)?.as_ref()?).filter(|e| e.is("IFCPROPERTYENUMERATION"))?.args().ok()?.get(2)?.as_ref(),
        t if t.starts_with("IFCQUANTITY") => 2,
        _ => return None,
    };
    a.get(at)?.as_ref()
}

/// The unit type of a quantity entity (`IFCQUANTITYAREA` → `AREAUNIT`).
pub(crate) fn quantity_unit_type(entity_type: &str) -> Option<&'static str> {
    Some(match entity_type {
        "IFCQUANTITYLENGTH" => "LENGTHUNIT",
        "IFCQUANTITYAREA" => "AREAUNIT",
        "IFCQUANTITYVOLUME" => "VOLUMEUNIT",
        "IFCQUANTITYWEIGHT" => "MASSUNIT",
        "IFCQUANTITYTIME" => "TIMEUNIT",
        _ => return None,
    })
}

/// The name (`METRE`) of the SI unit that the named unit `id` is a multiple of,
/// or the derived unit it is defined by.
fn si_base(m: &Model, mut id: u64) -> Option<Result<String, u64>> {
    for _ in 0..=MAX_UNIT_CHAIN {
        let e = m.get(id)?;
        let a = e.args().ok()?;
        match e.type_name() {
            "IFCSIUNIT" => return enum_of(&a, 3).map(Ok),
            "IFCDERIVEDUNIT" => return Some(Err(id)),
            "IFCCONVERSIONBASEDUNIT" | "IFCCONVERSIONBASEDUNITWITHOFFSET" => id = m.get(a.get(3)?.as_ref()?)?.args().ok()?.get(1)?.as_ref()?,
            _ => return None,
        }
    }
    None
}

/// The symbol of the SI unit `name`: of the one [`SiScale`] leads to.
fn si_base_symbol(name: &str) -> String {
    match name {
        "GRAM" => "kg".into(),
        "DEGREE_CELSIUS" => "K".into(),
        name => si_name(name),
    }
}

/// The symbol of the SI unit that the unit `id` is a multiple of (`m` for a foot,
/// `m³/s` for m³/h); `None` for a damaged one.
fn si_symbol(m: &Model, id: u64) -> Option<String> {
    match si_base(m, id)? {
        Ok(name) => Some(si_base_symbol(&name)),
        Err(derived) => {
            let e = m.get(derived)?;
            derived_unit(m, &e.args().ok()?, 0, true).map(|(_, symbol)| symbol)
        }
    }
}

/// What a derived unit is made of, whatever the size of its parts: the unit type
/// and exponent of each (`MASSUNIT` 1, `AREAUNIT` -1).
fn parts(m: &Model, id: u64) -> Option<Parts> {
    let mut parts = Parts::new();
    for el in m.get(id)?.args().ok()?.first()?.as_refs() {
        let ea = m.get(el)?.args().ok()?;
        let unit_type = enum_of(&m.get(ea.first()?.as_ref()?)?.args().ok()?, 1)?;
        *parts.entry(unit_type).or_default() += derived_exponent(&ea)?;
    }
    Some(parts)
}

/// The symbol of the unit entity `id` (`mm`, `kW`); `None` when it is not a unit.
pub fn unit_symbol(m: &Model, id: u64) -> Option<String> {
    named_unit(m, id).map(|(_, symbol)| symbol)
}

/// `(unit type, symbol)` of a unit entity: SI, conversion based, derived or monetary.
fn named_unit(m: &Model, id: u64) -> Option<(String, String)> {
    named_unit_depth(m, id, 0)
}

fn named_unit_depth(m: &Model, id: u64, depth: usize) -> Option<(String, String)> {
    if depth > MAX_UNIT_CHAIN {
        return None;
    }
    let e = m.get(id)?;
    let a = e.args().ok()?;
    match e.type_name() {
        "IFCSIUNIT" => {
            let t = enum_of(&a, 1)?;
            let prefix = enum_of(&a, 2).map_or("", |p| si_prefix(&p));
            let name = si_name(&enum_of(&a, 3)?);
            // a prefix applies to the base unit: MILLI SQUARE_METRE is mm²
            Some((t, format!("{prefix}{name}")))
        }
        "IFCCONVERSIONBASEDUNIT" | "IFCCONVERSIONBASEDUNITWITHOFFSET" => {
            let t = enum_of(&a, 1)?;
            let name = attr::text(&a, 2)?;
            Some((t, conversion_name(&name)))
        }
        "IFCDERIVEDUNIT" => derived_unit(m, &a, depth, false),
        // `pieces`: only a name
        "IFCCONTEXTDEPENDENTUNIT" => Some((enum_of(&a, 1)?, attr::text(&a, 2)?)),
        "IFCMONETARYUNIT" => {
            let s = attr::text(&a, 0).or_else(|| a.first()?.as_enum().map(str::to_string))?;
            Some(("MONETARYUNIT".into(), s))
        }
        _ => None,
    }
}

/// How values in the unit entity `id` become SI, as the file defines the unit:
/// the prefix of an `IfcSIUnit`, the factor (and offset) of a conversion based
/// unit, the product of the parts of an `IfcDerivedUnit`. `None` for a unit
/// without a definition to follow (context dependent, monetary, damaged).
pub fn si_scale(m: &Model, id: u64) -> Option<SiScale> {
    let scale = si_scale_depth(m, id, 0, true)?;
    (scale.factor.is_finite() && scale.factor > 0.0 && scale.offset.is_finite()).then_some(scale)
}

/// `derived`: whether a derived unit may be followed. Not inside another one:
/// a file could make them multiply without end.
fn si_scale_depth(m: &Model, id: u64, depth: usize, derived: bool) -> Option<SiScale> {
    if depth > MAX_UNIT_CHAIN {
        return None;
    }
    let e = m.get(id)?;
    let a = e.args().ok()?;
    let unit_type = |a: &[Value]| enum_of(a, 1);
    match e.type_name() {
        "IFCSIUNIT" => {
            let name = enum_of(&a, 3)?;
            // a prefix applies to the base unit: MILLI SQUARE_METRE is mm²
            let power = match name.as_str() {
                "SQUARE_METRE" => 2,
                "CUBIC_METRE" => 3,
                _ => 1,
            };
            let prefix = match enum_of(&a, 2) {
                Some(p) => si_prefix_exponent(&p)?,
                None => 0,
            };
            // the SI unit of mass is the kilogram
            let exponent = prefix * power - if name == "GRAM" { 3 } else { 0 };
            // 1 / 10^n is the closest number to 10^-n; 10^-n computed is not always
            let factor = if exponent < 0 { 1.0 / 10f64.powi(-exponent) } else { 10f64.powi(exponent) };
            Some(SiScale { factor, offset: if name == "DEGREE_CELSIUS" { -273.15 / factor } else { 0.0 } })
        }
        "IFCCONVERSIONBASEDUNIT" | "IFCCONVERSIONBASEDUNITWITHOFFSET" => {
            let measure = m.get(a.get(3)?.as_ref()?)?.args().ok()?;
            let of = measure.get(1)?.as_ref()?;
            let base = m.get(of)?;
            // a factor to a unit of another kind says nothing
            if base.type_name() != "IFCDERIVEDUNIT" && unit_type(&base.args().ok()?) != unit_type(&a) {
                return None;
            }
            let factor = number(measure.first()?)? * si_scale_depth(m, of, depth + 1, derived)?.factor;
            // f = 1.8 k - 459.67 for °F: the offset is in this unit
            let offset = a.get(4).and_then(number).unwrap_or(0.0);
            Some(SiScale { factor, offset })
        }
        "IFCDERIVEDUNIT" if derived => {
            let mut factor = 1.0;
            for el in a.first()?.as_refs() {
                let ea = m.get(el)?.args().ok()?;
                let of = ea.first()?.as_ref()?;
                // per degree: °C and K are the same step, so no offset
                factor *= si_scale_depth(m, of, depth + 1, false)?.factor.powi(derived_exponent(&ea)? as i32);
            }
            Some(SiScale { factor, offset: 0.0 })
        }
        _ => None,
    }
}

/// The enumeration value at `i`, in capitals: some exporters write `.milli.`.
pub(crate) fn enum_of(a: &[Value], i: usize) -> Option<String> {
    a.get(i)?.as_enum().map(str::to_ascii_uppercase)
}

/// What to know about the units of `m` before using its sizes: an SI unit
/// whose prefix no version of IFC has (`.MILI.`) is read as if it had none, and
/// the units of the first project are used for all of a file with several.
pub fn unit_warnings(m: &Model) -> Vec<String> {
    let unknown = m.by_type("IFCSIUNIT").filter_map(|e| {
        let a = e.args().ok()?;
        let prefix = enum_of(&a, 2).filter(|p| si_prefix_exponent(p).is_none())?;
        let name = si_name(&enum_of(&a, 3)?);
        Some(format!("#{}: the unit prefix .{prefix}. is unknown, so the unit is read as {name}: values in it may be wrong by a power of ten", e.id()))
    });
    unknown.chain(other_projects(m)).collect()
}

/// The projects after the first whose units are not those of the first.
fn other_projects(m: &Model) -> Vec<String> {
    let projects: Vec<(u64, Units)> = m.by_type("IFCPROJECT").map(|p| (p.id(), Units::of_assignment(m, p.args().ok().and_then(|a| a.get(8)?.as_ref())))).collect();
    let Some(((first, units), others)) = projects.split_first() else { return vec![] };
    let differ = |other: &Units| {
        let mut kinds: Vec<_> = other.by_type.iter().filter(|(kind, symbol)| units.symbol(kind).is_some_and(|s| s != symbol.as_str())).collect();
        kinds.sort();
        // sizes first: they are what goes wrong
        kinds.sort_by_key(|(kind, _)| *kind != "LENGTHUNIT");
        kinds.iter().map(|(kind, symbol)| format!("{symbol}, not {}", units.symbol(kind).unwrap_or_default())).collect::<Vec<_>>().join("; ")
    };
    let differing = others.iter().map(|(id, other)| (id, differ(other))).filter(|(_, d)| !d.is_empty());
    differing.map(|(id, d)| format!("the project #{id} has other units than the first one, #{first} ({d}): the units of #{first} are used for the whole file, so sizes and values of #{id} may be wrong")).collect()
}

/// The number in a value, typed or not.
fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Real(x) => Some(*x),
        Value::Int(i) => Some(*i as f64),
        Value::Typed(_, inner) => number(inner),
        _ => None,
    }
}

/// `(unit type, symbol)` of an IfcDerivedUnit (its attributes `a`); `si`: the
/// symbol of the same unit made of SI units (m³/s for m³/h).
fn derived_unit(m: &Model, a: &[Value], depth: usize, si: bool) -> Option<(String, String)> {
    let t = enum_of(a, 1).unwrap_or_else(|| USERDEFINED.into());
    let (mut num, mut den) = (Vec::new(), Vec::new());
    for el in a.first()?.as_refs() {
        let ea = m.get(el)?.args().ok()?;
        // an element's unit is a named unit (SI or conversion based), never a
        // derived one: no recursion, so a self-referencing unit cannot fan out
        let uid = ea.first()?.as_ref()?;
        if !matches!(m.get(uid)?.type_name(), "IFCSIUNIT" | "IFCCONVERSIONBASEDUNIT" | "IFCCONVERSIONBASEDUNITWITHOFFSET") {
            return None;
        }
        let sym = if si { si_base_symbol(&si_base(m, uid)?.ok()?) } else { named_unit_depth(m, uid, depth + 1)?.1 };
        let exp = derived_exponent(&ea)?;
        let part = |n: i64| if n == 1 { sym.clone() } else { format!("{sym}{}", superscript(n)) };
        if exp > 0 {
            num.push(part(exp));
        } else if exp < 0 {
            den.push(part(-exp));
        }
    }
    // SI parts: the usual name of what they make (kg/(K·s³) is W/(m²·K))
    if let Some(sym) = derived_dims(m, a, si).and_then(|d| canonical_derived(&t, d)) {
        return Some((t, sym.to_string()));
    }
    let num = if num.is_empty() { "1".to_string() } else { num.join("·") };
    let s = match den.len() {
        0 => num,
        1 => format!("{num}/{}", den[0]),
        _ => format!("{num}/({})", den.join("·")),
    };
    Some((t, s))
}

/// Dimensions: powers of length, mass, time, temperature, current, amount, light.
type Dims = [i32; 7];

/// The dimensions of an unprefixed SI unit (kilogram included); None for any
/// other (a prefix, a conversion-based unit).
fn si_dims(m: &Model, id: u64) -> Option<Dims> {
    let e = m.get(id)?;
    if e.type_name() != "IFCSIUNIT" {
        return None;
    }
    let a = e.args().ok()?;
    let name = enum_of(&a, 3)?;
    match (enum_of(&a, 2).as_deref(), name.as_str()) {
        (Some("KILO"), "GRAM") => si_base_dims("GRAM"),
        (Some(_), _) | (None, "GRAM" | "DEGREE_CELSIUS") => None,
        (None, name) => si_base_dims(name),
    }
}

/// The dimensions of the SI unit that [`SiScale`] leads to from the unit `name`.
fn si_base_dims(name: &str) -> Option<Dims> {
    Some(match name {
        "GRAM" => [0, 1, 0, 0, 0, 0, 0],
        "METRE" => [1, 0, 0, 0, 0, 0, 0],
        "SQUARE_METRE" => [2, 0, 0, 0, 0, 0, 0],
        "CUBIC_METRE" => [3, 0, 0, 0, 0, 0, 0],
        "SECOND" => [0, 0, 1, 0, 0, 0, 0],
        "KELVIN" | "DEGREE_CELSIUS" => [0, 0, 0, 1, 0, 0, 0],
        "AMPERE" => [0, 0, 0, 0, 1, 0, 0],
        "MOLE" => [0, 0, 0, 0, 0, 1, 0],
        "CANDELA" => [0, 0, 0, 0, 0, 0, 1],
        "WATT" => [2, 1, -3, 0, 0, 0, 0],
        "JOULE" => [2, 1, -2, 0, 0, 0, 0],
        "NEWTON" => [1, 1, -2, 0, 0, 0, 0],
        "PASCAL" => [-1, 1, -2, 0, 0, 0, 0],
        _ => return None,
    })
}

/// Most an `IfcDerivedUnitElement` exponent may be (either sign): beyond it
/// the unit is not read (no real unit needs more; larger ones would overflow).
const MAX_EXPONENT: i64 = 32;

/// The exponent of a derived unit element (its args), within [`MAX_EXPONENT`].
fn derived_exponent(ea: &[crate::Value<'_>]) -> Option<i64> {
    ea.get(1)?.as_int().filter(|e| (-MAX_EXPONENT..=MAX_EXPONENT).contains(e))
}

/// The dimensions of a derived unit (its args) made only of SI units; `si`: of
/// one made of any units, as if of the SI units they are multiples of.
fn derived_dims(m: &Model, a: &[crate::Value<'_>], si: bool) -> Option<Dims> {
    let mut d: Dims = [0; 7];
    for el in a.first()?.as_refs() {
        let ea = m.get(el)?.args().ok()?;
        let uid = ea.first()?.as_ref()?;
        let part = if si { si_base_dims(&si_base(m, uid)?.ok()?)? } else { si_dims(m, uid)? };
        let exp = derived_exponent(&ea)? as i32;
        for k in 0..7 {
            d[k] = d[k].checked_add(part[k] * exp)?;
        }
    }
    Some(d)
}

/// The usual symbol of a derived unit type with these SI dimensions.
fn canonical_derived(t: &str, d: Dims) -> Option<&'static str> {
    const TABLE: &[(&str, Dims, &str)] = &[
        ("THERMALTRANSMITTANCEUNIT", [0, 1, -3, -1, 0, 0, 0], "W/(m²·K)"),
        ("THERMALCONDUCTANCEUNIT", [1, 1, -3, -1, 0, 0, 0], "W/(m·K)"),
        ("HEATFLUXDENSITYUNIT", [0, 1, -3, 0, 0, 0, 0], "W/m²"),
        ("MASSDENSITYUNIT", [-3, 1, 0, 0, 0, 0, 0], "kg/m³"),
        ("LINEARVELOCITYUNIT", [1, 0, -1, 0, 0, 0, 0], "m/s"),
        ("VOLUMETRICFLOWRATEUNIT", [3, 0, -1, 0, 0, 0, 0], "m³/s"),
        ("MASSFLOWRATEUNIT", [0, 1, -1, 0, 0, 0, 0], "kg/s"),
        ("LINEARFORCEUNIT", [0, 1, -2, 0, 0, 0, 0], "N/m"),
        ("PLANARFORCEUNIT", [-1, 1, -2, 0, 0, 0, 0], "N/m²"),
        ("SPECIFICHEATCAPACITYUNIT", [2, 0, -2, -1, 0, 0, 0], "J/(kg·K)"),
        ("HEATINGVALUEUNIT", [2, 0, -2, 0, 0, 0, 0], "J/kg"),
        ("MOMENTOFINERTIAUNIT", [4, 0, 0, 0, 0, 0, 0], "m⁴"),
        ("TORQUEUNIT", [2, 1, -2, 0, 0, 0, 0], "N·m"),
    ];
    TABLE.iter().find(|(n, dims, _)| *n == t && *dims == d).map(|x| x.2)
}

/// The power of ten of an SI prefix.
fn si_prefix_exponent(p: &str) -> Option<i32> {
    Some(match p {
        "EXA" => 18,
        "PETA" => 15,
        "TERA" => 12,
        "GIGA" => 9,
        "MEGA" => 6,
        "KILO" => 3,
        "HECTO" => 2,
        "DECA" => 1,
        "DECI" => -1,
        "CENTI" => -2,
        "MILLI" => -3,
        "MICRO" => -6,
        "NANO" => -9,
        "PICO" => -12,
        "FEMTO" => -15,
        "ATTO" => -18,
        _ => return None,
    })
}

fn si_prefix(p: &str) -> &'static str {
    match p {
        "EXA" => "E",
        "PETA" => "P",
        "TERA" => "T",
        "GIGA" => "G",
        "MEGA" => "M",
        "KILO" => "k",
        "HECTO" => "h",
        "DECA" => "da",
        "DECI" => "d",
        "CENTI" => "c",
        "MILLI" => "m",
        "MICRO" => "µ",
        "NANO" => "n",
        "PICO" => "p",
        "FEMTO" => "f",
        "ATTO" => "a",
        _ => "",
    }
}

fn si_name(n: &str) -> String {
    match n {
        "METRE" => "m",
        "SQUARE_METRE" => "m²",
        "CUBIC_METRE" => "m³",
        "GRAM" => "g",
        "SECOND" => "s",
        "AMPERE" => "A",
        "KELVIN" => "K",
        "MOLE" => "mol",
        "CANDELA" => "cd",
        "RADIAN" => "rad",
        "STERADIAN" => "sr",
        "HERTZ" => "Hz",
        "NEWTON" => "N",
        "PASCAL" => "Pa",
        "JOULE" => "J",
        "WATT" => "W",
        "COULOMB" => "C",
        "VOLT" => "V",
        "FARAD" => "F",
        "OHM" => "Ω",
        "SIEMENS" => "S",
        "WEBER" => "Wb",
        "TESLA" => "T",
        "HENRY" => "H",
        "DEGREE_CELSIUS" => "°C",
        "LUMEN" => "lm",
        "LUX" => "lx",
        "BECQUEREL" => "Bq",
        "GRAY" => "Gy",
        "SIEVERT" => "Sv",
        "LITRE" => "L",
        other => return other.to_ascii_lowercase(),
    }
    .to_string()
}

/// Common names of conversion based units (`'DEGREE'`, `'FOOT'`); others as written.
fn conversion_name(n: &str) -> String {
    match n.trim().to_ascii_uppercase().as_str() {
        "DEGREE" | "DEGREES" => "°",
        "FOOT" | "FEET" => "ft",
        "INCH" | "INCHES" => "in",
        "YARD" => "yd",
        "MILE" => "mi",
        "SQUARE FOOT" | "SQUARE_FOOT" | "SQUARE FEET" => "ft²",
        "SQUARE INCH" | "SQUARE_INCH" => "in²",
        "CUBIC FOOT" | "CUBIC_FOOT" | "CUBIC FEET" => "ft³",
        "CUBIC INCH" | "CUBIC_INCH" => "in³",
        "POUND" | "POUNDS" => "lb",
        "GALLON" | "US GALLON" => "gal",
        "ACRE" => "ac",
        "FAHRENHEIT" | "DEGREE FAHRENHEIT" => "°F",
        "MINUTE" => "min",
        "HOUR" => "h",
        "DAY" => "d",
        _ => return n.trim().to_string(),
    }
    .to_string()
}

fn superscript(n: i64) -> String {
    n.to_string()
        .chars()
        .map(|c| match c {
            '0' => '⁰',
            '1' => '¹',
            '2' => '²',
            '3' => '³',
            '4' => '⁴',
            '5' => '⁵',
            '6' => '⁶',
            '7' => '⁷',
            '8' => '⁸',
            '9' => '⁹',
            '-' => '⁻',
            c => c,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// IFClite issue 14664: the fifth unit of a chain was taken as a metre.
    #[test]
    fn long_chains_of_conversion_units() {
        // #1 = 0.5 #2, #2 = 2 #3, .., to a metre
        let chain = |factors: &[f64]| {
            let n = factors.len();
            let units: String = factors.iter().enumerate().map(|(i, f)| format!("#{}=IFCCONVERSIONBASEDUNIT($,.LENGTHUNIT.,'U{i}',#{});\n#{}=IFCMEASUREWITHUNIT(IFCLENGTHMEASURE({f:?}),#{});\n", i + 1, 100 + i, 100 + i, i + 2)).collect();
            let s = format!("ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n{units}#{}=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n#99=IFCUNITASSIGNMENT((#1));\nENDSEC;\nEND-ISO-10303-21;\n", n + 1);
            Model::from_bytes(s.into_bytes()).unwrap()
        };
        for factors in [&[0.5, 2., 2., 2., 2.][..], &[0.5, 2., 2., 2., 2., 2., 2., 2., 2., 2.]] {
            let m = chain(factors);
            let want: f64 = factors.iter().product();
            assert_eq!(Units::of(&m).si_scale("LENGTHUNIT").map(|s| s.factor), Some(want), "{factors:?}");
            assert_eq!(crate::geom::Kernel::units(&m).0, want, "{factors:?}");
        }
    }

    #[test]
    fn measures_name_their_unit_type() {
        assert_eq!(measure_unit_type("IFCLENGTHMEASURE").as_deref(), Some("LENGTHUNIT"));
        assert_eq!(measure_unit_type("IFCPOSITIVELENGTHMEASURE").as_deref(), Some("LENGTHUNIT"));
        assert_eq!(measure_unit_type("IFCNONNEGATIVELENGTHMEASURE").as_deref(), Some("LENGTHUNIT"));
        assert_eq!(measure_unit_type("IFCTHERMALTRANSMITTANCEMEASURE").as_deref(), Some("THERMALTRANSMITTANCEUNIT"));
        assert_eq!(measure_unit_type("IFCCOUNTMEASURE"), None);
        assert_eq!(measure_unit_type("IFCPOSITIVERATIOMEASURE"), None);
        assert_eq!(measure_unit_type("IFCLABEL"), None);
    }

    #[test]
    fn every_measure_names_a_unit_type_of_the_schema() {
        for schema in ifcnext_write::schema::tables::all() {
            let unit_types: Vec<&str> = ["IFCUNITENUM", "IFCDERIVEDUNITENUM"].iter().flat_map(|e| schema.enumeration(e).unwrap()).copied().collect();
            let measures: Vec<&str> = ["IFCMEASUREVALUE", "IFCDERIVEDMEASUREVALUE"].iter().flat_map(|s| &schema.type_def(s).unwrap().items).copied().collect();
            assert!(measures.len() > 70, "{}", measures.len());
            for m in measures {
                if let Some(t) = measure_unit_type(m).filter(|t| t != "MONETARYUNIT") {
                    assert!(unit_types.contains(&t.as_str()), "{m} -> {t}");
                }
            }
        }
        assert_eq!(measure_unit_type("IFCTHERMALCONDUCTIVITYMEASURE").as_deref(), Some("THERMALCONDUCTANCEUNIT"));
    }

    #[test]
    fn project_units_explicit_units_and_derived_units() {
        let s = "ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
            #1=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
            #2=IFCSIUNIT(*,.AREAUNIT.,$,.SQUARE_METRE.);\n\
            #3=IFCSIUNIT(*,.MASSUNIT.,.KILO.,.GRAM.);\n\
            #4=IFCDIMENSIONALEXPONENTS(0,0,0,0,0,0,0);\n\
            #5=IFCMEASUREWITHUNIT(IFCPLANEANGLEMEASURE(0.0174532925),#6);\n\
            #6=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);\n\
            #7=IFCCONVERSIONBASEDUNIT(#4,.PLANEANGLEUNIT.,'DEGREE',#5);\n\
            #8=IFCSIUNIT(*,.POWERUNIT.,$,.WATT.);\n\
            #9=IFCSIUNIT(*,.THERMODYNAMICTEMPERATUREUNIT.,$,.KELVIN.);\n\
            #10=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n\
            #11=IFCDERIVEDUNITELEMENT(#8,1);\n\
            #12=IFCDERIVEDUNITELEMENT(#10,-2);\n\
            #13=IFCDERIVEDUNITELEMENT(#9,-1);\n\
            #14=IFCDERIVEDUNIT((#11,#12,#13),.THERMALTRANSMITTANCEUNIT.,$);\n\
            #20=IFCUNITASSIGNMENT((#1,#2,#3,#7,#14));\n\
            #21=IFCPROJECT('p',$,'P',$,$,$,$,$,#20);\n\
            ENDSEC;\nEND-ISO-10303-21;\n";
        let m = Model::from_bytes(s.as_bytes().to_vec()).unwrap();
        let u = Units::of(&m);
        assert_eq!(u.symbol("LENGTHUNIT"), Some("mm"));
        assert_eq!(u.symbol("AREAUNIT"), Some("m²"));
        assert_eq!(u.symbol("MASSUNIT"), Some("kg"));
        assert_eq!(u.symbol("PLANEANGLEUNIT"), Some("°"));
        assert_eq!(u.symbol("THERMALTRANSMITTANCEUNIT"), Some("W/(m²·K)"));
        assert_eq!(u.resolve(&m, &UnitOf::Explicit(10)).as_deref(), Some("m"));
        assert_eq!(u.resolve(&m, &UnitOf::Type("VOLUMEUNIT".into())), None);
        assert_eq!(u.resolve(&m, &UnitOf::None), None);
    }

    /// IFClite issue 14566: a file merged from two projects is read with the
    /// units of the first, and nothing said that the second had others.
    #[test]
    fn a_second_project_with_other_units_is_said() {
        let of = |second: &str| {
            let s = format!(
                "ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
                #1=IFCPROJECT('p',$,'P',$,$,$,$,$,#2);\n#2=IFCUNITASSIGNMENT((#3,#4));\n#3=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n#4=IFCSIUNIT(*,.AREAUNIT.,$,.SQUARE_METRE.);\n\
                #5=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n#6=IFCUNITASSIGNMENT((#4,#5));\n#7=IFCPROJECT('q',$,'Q',$,$,$,$,$,{second});\nENDSEC;\nEND-ISO-10303-21;\n"
            );
            unit_warnings(&Model::from_bytes(s.into_bytes()).unwrap())
        };
        assert_eq!(of("#6"), ["the project #7 has other units than the first one, #1 (m, not mm): the units of #1 are used for the whole file, so sizes and values of #7 may be wrong"]);
        assert_eq!((of("#2"), of("$")), (vec![], vec![]), "the same units, or none");
    }

    #[test]
    fn si_derived_units_get_their_usual_name() {
        // what Revit writes for a U-value: kg·K⁻¹·s⁻³
        let s = "ISO-10303-21;
HEADER;
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
            #1=IFCSIUNIT(*,.MASSUNIT.,.KILO.,.GRAM.);
            #2=IFCSIUNIT(*,.THERMODYNAMICTEMPERATUREUNIT.,$,.KELVIN.);
            #3=IFCSIUNIT(*,.TIMEUNIT.,$,.SECOND.);
            #4=IFCDERIVEDUNITELEMENT(#1,1);
            #5=IFCDERIVEDUNITELEMENT(#2,-1);
            #6=IFCDERIVEDUNITELEMENT(#3,-3);
            #7=IFCDERIVEDUNIT((#4,#5,#6),.THERMALTRANSMITTANCEUNIT.,$);
            #8=IFCDERIVEDUNIT((#4,#5,#6),.USERDEFINED.,$);
            ENDSEC;
END-ISO-10303-21;
";
        let m = Model::from_bytes(s.as_bytes().to_vec()).unwrap();
        assert_eq!(named_unit_depth(&m, 7, 0).unwrap().1, "W/(m²·K)");
        assert_eq!(named_unit_depth(&m, 8, 0).unwrap().1, "kg/(K·s³)");
    }

    #[test]
    fn units_say_what_they_are_in_si() {
        let s = "ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
            #1=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
            #2=IFCSIUNIT(*,.AREAUNIT.,.MILLI.,.SQUARE_METRE.);\n\
            #3=IFCSIUNIT(*,.VOLUMEUNIT.,.DECI.,.CUBIC_METRE.);\n\
            #4=IFCSIUNIT(*,.MASSUNIT.,.KILO.,.GRAM.);\n\
            #5=IFCSIUNIT(*,.MASSUNIT.,$,.GRAM.);\n\
            #6=IFCSIUNIT(*,.POWERUNIT.,.KILO.,.WATT.);\n\
            #7=IFCSIUNIT(*,.THERMODYNAMICTEMPERATUREUNIT.,$,.DEGREE_CELSIUS.);\n\
            #8=IFCSIUNIT(*,.THERMODYNAMICTEMPERATUREUNIT.,$,.KELVIN.);\n\
            #9=IFCMEASUREWITHUNIT(IFCTHERMODYNAMICTEMPERATUREMEASURE(0.555555555555556),#8);\n\
            #10=IFCCONVERSIONBASEDUNITWITHOFFSET($,.THERMODYNAMICTEMPERATUREUNIT.,'FAHRENHEIT',#9,-459.67);\n\
            #11=IFCMEASUREWITHUNIT(IFCLENGTHMEASURE(304.8),#1);\n\
            #12=IFCCONVERSIONBASEDUNIT($,.LENGTHUNIT.,'FOOT',#11);\n\
            #13=IFCDERIVEDUNITELEMENT(#6,1);\n\
            #14=IFCDERIVEDUNITELEMENT(#1,-2);\n\
            #15=IFCDERIVEDUNITELEMENT(#7,-1);\n\
            #16=IFCDERIVEDUNIT((#13,#14,#15),.THERMALTRANSMITTANCEUNIT.,$);\n\
            #17=IFCCONVERSIONBASEDUNIT($,.AREAUNIT.,'ACRE',#11);\n\
            #18=IFCMEASUREWITHUNIT(IFCLENGTHMEASURE(1.),#19);\n\
            #19=IFCCONVERSIONBASEDUNIT($,.LENGTHUNIT.,'ITSELF',#18);\n\
            #20=IFCMEASUREWITHUNIT(IFCLENGTHMEASURE(0.),#1);\n\
            #21=IFCCONVERSIONBASEDUNIT($,.LENGTHUNIT.,'NOTHING',#20);\n\
            #22=IFCMONETARYUNIT('EUR');\n\
            #23=IFCDERIVEDUNITELEMENT(#16,2);\n\
            #24=IFCDERIVEDUNIT((#23),.USERDEFINED.,$);\n\
            #30=IFCUNITASSIGNMENT((#1,#7));\n\
            ENDSEC;\nEND-ISO-10303-21;\n";
        let m = Model::from_bytes(s.as_bytes().to_vec()).unwrap();
        let to_si = |id, x| si_scale(&m, id).map(|s| s.to_si(x));
        assert_eq!((to_si(1, 1.0), to_si(2, 1.0), to_si(3, 1.0)), (Some(1e-3), Some(1e-6), Some(1e-3)), "a prefix is squared and cubed with its unit");
        assert_eq!((to_si(4, 5.0), to_si(5, 5.0), to_si(6, 1.5)), (Some(5.0), Some(5e-3), Some(1500.0)));
        assert_eq!((to_si(7, 20.0), to_si(8, 20.0)), (Some(293.15), Some(20.0)));
        assert!((to_si(10, 32.0).unwrap() - 273.15).abs() < 1e-9 && (to_si(12, 10.0).unwrap() - 3.048).abs() < 1e-12);
        assert!((to_si(16, 1.0).unwrap() - 1e9).abs() < 1.0, "kW/(mm²·°C)");
        for (id, why) in [(17, "an area in millimetres"), (19, "a unit defined by itself"), (21, "a unit worth nothing"), (22, "money"), (24, "a derived unit of a derived one")] {
            assert_eq!(si_scale(&m, id), None, "{why}");
        }
        let u = Units::of(&m);
        assert_eq!(u.si_scale("LENGTHUNIT"), Some(SiScale { factor: 1e-3, offset: 0.0 }));
        assert_eq!(u.si_scale("THERMODYNAMICTEMPERATUREUNIT"), Some(SiScale { factor: 1.0, offset: -273.15 }));
        assert_eq!(u.si_scale("POWERUNIT"), None);
        // from a value's own unit to the project's: mm, °C, and SI where it has none
        assert_eq!((u.in_project_unit(&m, 1, 2.3), u.in_project_unit(&m, 6, 1.5)), (Some(2.3), Some(1500.0)));
        assert!((u.in_project_unit(&m, 10, 212.0).unwrap() - 100.0).abs() < 1e-9 && u.in_project_unit(&m, 8, 293.15) == Some(20.0));
        assert_eq!(u.in_project_unit(&m, 22, 5.0), None);
        let metre = SiScale { factor: 1.0, offset: 0.0 };
        let mm = SiScale { factor: 1e-3, offset: 0.0 };
        assert_eq!((metre.convert(2.3, mm), mm.convert(2300.0, metre)), (2300.0, 2.3), "no digits lost");
    }

    /// IFClite issues 14565 and 15057: `.milli.` was read as no prefix, so a
    /// model in millimetres came out in metres, and `.MILI.` did so in silence.
    #[test]
    fn prefixes_in_lower_case_and_unknown_ones() {
        let unit = |unit: &str| {
            let s = format!("ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n#1={unit};\n#2=IFCUNITASSIGNMENT((#1));\nENDSEC;\nEND-ISO-10303-21;\n");
            Model::from_bytes(s.into_bytes()).unwrap()
        };
        for text in ["IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.)", "IFCSIUNIT(*,.LENGTHUNIT.,.milli.,.METRE.)", "IFCSIUNIT(*,.lengthunit.,.Milli.,.metre.)"] {
            let m = unit(text);
            let u = Units::of(&m);
            assert_eq!((u.symbol("LENGTHUNIT"), u.si_scale("LENGTHUNIT").map(|s| s.factor)), (Some("mm"), Some(1e-3)), "{text}");
            assert_eq!(crate::geom::Kernel::units(&m).0, 1e-3, "{text}");
            assert_eq!(unit_warnings(&m), [""; 0]);
        }
        let m = unit("IFCSIUNIT(*,.LENGTHUNIT.,.MILI.,.METRE.)");
        assert_eq!(Units::of(&m).si_scale("LENGTHUNIT"), None);
        assert_eq!(unit_warnings(&m), ["#1: the unit prefix .MILI. is unknown, so the unit is read as m: values in it may be wrong by a power of ten"]);
    }

    #[test]
    fn monetary_units_by_enum_or_text_and_conversion_units() {
        let s = "ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
            #1=IFCMONETARYUNIT(.EUR.);\n#2=IFCMONETARYUNIT('USD');\n#3=IFCMONETARYUNIT($);\n\
            #4=IFCCONVERSIONBASEDUNIT($,.LENGTHUNIT.,'FOOT',$);\n#5=IFCCONVERSIONBASEDUNIT($,.LENGTHUNIT.,$,$);\n\
            ENDSEC;\nEND-ISO-10303-21;\n";
        let m = Model::from_bytes(s.as_bytes().to_vec()).unwrap();
        let unit = |id: u64| named_unit(&m, id).map(|(_, symbol)| symbol);
        assert_eq!((unit(1).as_deref(), unit(2).as_deref(), unit(3)), (Some("EUR"), Some("USD"), None));
        assert_eq!((unit(4).as_deref(), unit(5)), (Some("ft"), None));
    }

    #[test]
    fn hostile_derived_units_are_rejected_fast() {
        let x40 = vec!["#5"; 40].join(",");
        let s = format!(
            "ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
            #1=IFCSIUNIT(*,.POWERUNIT.,$,.WATT.);\n\
            #2=IFCDERIVEDUNITELEMENT(#1,2000000000);\n\
            #3=IFCDERIVEDUNITELEMENT(#1,-9223372036854775808);\n\
            #4=IFCDERIVEDUNITELEMENT(#6,1);\n\
            #5=IFCDERIVEDUNITELEMENT(#6,1);\n\
            #6=IFCDERIVEDUNIT(({x40}),.USERDEFINED.,$);\n\
            #7=IFCDERIVEDUNIT((#2),.THERMALTRANSMITTANCEUNIT.,$);\n\
            #8=IFCDERIVEDUNIT((#3),.HEATFLUXDENSITYUNIT.,$);\n\
            #9=IFCDERIVEDUNITELEMENT(#1,32);\n\
            #10=IFCDERIVEDUNIT((#9),.LINEARFORCEUNIT.,$);\n\
            #11=IFCDERIVEDUNIT((#4),.MASSDENSITYUNIT.,$);\n\
            #20=IFCUNITASSIGNMENT((#6,#7,#8,#10,#11));\n\
            ENDSEC;\nEND-ISO-10303-21;\n"
        );
        let m = Model::from_bytes(s.into_bytes()).unwrap();
        let t = std::time::Instant::now();
        let u = Units::of(&m);
        assert!(t.elapsed().as_secs() < 1, "{:?}", t.elapsed());
        assert_eq!(u.symbol("USERDEFINED"), None, "a derived unit made of derived units");
        assert_eq!(u.symbol("MASSDENSITYUNIT"), None);
        assert_eq!(u.symbol("THERMALTRANSMITTANCEUNIT"), None, "exponent 2e9");
        assert_eq!(u.symbol("HEATFLUXDENSITYUNIT"), None, "exponent i64::MIN");
        assert_eq!(u.symbol("LINEARFORCEUNIT"), Some("W³²"), "the largest exponent read");
    }
}
