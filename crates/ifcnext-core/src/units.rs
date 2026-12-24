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
}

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
        let mut by_type = FxMap::default();
        if let Some(a) = assignment.and_then(|id| m.get(id)).filter(|e| e.is("IFCUNITASSIGNMENT")) {
            if let Some(list) = a.args().ok().and_then(|a| a.first().map(|v| v.as_refs())) {
                for id in list {
                    if let Some((t, s)) = named_unit(m, id) {
                        by_type.entry(t).or_insert(s);
                    }
                }
            }
        }
        Units { by_type }
    }

    /// The symbol of a unit type (`LENGTHUNIT` → `mm`).
    pub fn symbol(&self, unit_type: &str) -> Option<&str> {
        self.by_type.get(unit_type).map(String::as_str)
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
            UnitOf::Explicit(id) => named_unit(m, *id).map(|(_, s)| s),
        }
    }
}

/// The unit type a typed value measures: `IFCLENGTHMEASURE` → `LENGTHUNIT`,
/// `IFCPOSITIVELENGTHMEASURE` → `LENGTHUNIT`; `None` for values without units.
pub(crate) fn measure_unit_type(measure: &str) -> Option<String> {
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

/// `(unit type, symbol)` of a unit entity: SI, conversion based, derived or monetary.
fn named_unit(m: &Model, id: u64) -> Option<(String, String)> {
    named_unit_depth(m, id, 0)
}

fn named_unit_depth(m: &Model, id: u64, depth: usize) -> Option<(String, String)> {
    if depth > 4 {
        return None;
    }
    let e = m.get(id)?;
    let a = e.args().ok()?;
    match e.type_name() {
        "IFCSIUNIT" => {
            let t = a.get(1)?.as_enum()?.to_string();
            let prefix = a.get(2).and_then(|v| v.as_enum()).map(si_prefix).unwrap_or("");
            let name = si_name(a.get(3)?.as_enum()?);
            // a prefix applies to the base unit: MILLI SQUARE_METRE is mm²
            Some((t, format!("{prefix}{name}")))
        }
        "IFCCONVERSIONBASEDUNIT" | "IFCCONVERSIONBASEDUNITWITHOFFSET" => {
            let t = a.get(1)?.as_enum()?.to_string();
            let name = attr::text(&a, 2)?;
            Some((t, conversion_name(&name)))
        }
        "IFCDERIVEDUNIT" => derived_unit(m, &a, depth),
        "IFCMONETARYUNIT" => {
            let s = attr::text(&a, 0).or_else(|| a.first()?.as_enum().map(str::to_string))?;
            Some(("MONETARYUNIT".into(), s))
        }
        _ => None,
    }
}

/// `(unit type, symbol)` of an IfcDerivedUnit (its attributes `a`).
fn derived_unit(m: &Model, a: &[Value], depth: usize) -> Option<(String, String)> {
    let t = a.get(1).and_then(|v| v.as_enum()).unwrap_or("USERDEFINED").to_string();
    let (mut num, mut den) = (Vec::new(), Vec::new());
    for el in a.first()?.as_refs() {
        let ea = m.get(el)?.args().ok()?;
        // an element's unit is a named unit (SI or conversion based), never a
        // derived one: no recursion, so a self-referencing unit cannot fan out
        let uid = ea.first()?.as_ref()?;
        if !matches!(m.get(uid)?.type_name(), "IFCSIUNIT" | "IFCCONVERSIONBASEDUNIT" | "IFCCONVERSIONBASEDUNITWITHOFFSET") {
            return None;
        }
        let (_, sym) = named_unit_depth(m, uid, depth + 1)?;
        let exp = derived_exponent(&ea)?;
        let part = |n: i64| if n == 1 { sym.clone() } else { format!("{sym}{}", superscript(n)) };
        if exp > 0 {
            num.push(part(exp));
        } else if exp < 0 {
            den.push(part(-exp));
        }
    }
    // SI parts: the usual name of what they make (kg/(K·s³) is W/(m²·K))
    if let Some(sym) = derived_dims(m, a).and_then(|d| canonical_derived(&t, d)) {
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
    let prefix = a.get(2).and_then(|v| v.as_enum());
    let name = a.get(3)?.as_enum()?;
    let d = match (prefix, name) {
        (Some("KILO"), "GRAM") => [0, 1, 0, 0, 0, 0, 0],
        (Some(_), _) => return None,
        (None, "METRE") => [1, 0, 0, 0, 0, 0, 0],
        (None, "SQUARE_METRE") => [2, 0, 0, 0, 0, 0, 0],
        (None, "CUBIC_METRE") => [3, 0, 0, 0, 0, 0, 0],
        (None, "SECOND") => [0, 0, 1, 0, 0, 0, 0],
        (None, "KELVIN") => [0, 0, 0, 1, 0, 0, 0],
        (None, "AMPERE") => [0, 0, 0, 0, 1, 0, 0],
        (None, "MOLE") => [0, 0, 0, 0, 0, 1, 0],
        (None, "CANDELA") => [0, 0, 0, 0, 0, 0, 1],
        (None, "WATT") => [2, 1, -3, 0, 0, 0, 0],
        (None, "JOULE") => [2, 1, -2, 0, 0, 0, 0],
        (None, "NEWTON") => [1, 1, -2, 0, 0, 0, 0],
        (None, "PASCAL") => [-1, 1, -2, 0, 0, 0, 0],
        _ => return None,
    };
    Some(d)
}

/// Most an `IfcDerivedUnitElement` exponent may be (either sign): beyond it
/// the unit is not read (no real unit needs more; larger ones would overflow).
const MAX_EXPONENT: i64 = 32;

/// The exponent of a derived unit element (its args), within [`MAX_EXPONENT`].
fn derived_exponent(ea: &[crate::Value<'_>]) -> Option<i64> {
    ea.get(1)?.as_int().filter(|e| (-MAX_EXPONENT..=MAX_EXPONENT).contains(e))
}

/// The dimensions of a derived unit (its args) made only of SI units.
fn derived_dims(m: &Model, a: &[crate::Value<'_>]) -> Option<Dims> {
    let mut d: Dims = [0; 7];
    for el in a.first()?.as_refs() {
        let ea = m.get(el)?.args().ok()?;
        let part = si_dims(m, ea.first()?.as_ref()?)?;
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
