//! Unit symbols for property values: `mm`, `m²`, `kg`, `W/(m²·K)`, ..
//!
//! A value's unit is, in order: the unit given on the property or quantity
//! itself (`Unit` attribute), else the project's unit for its kind: the kind of
//! a typed value (`IFCLENGTHMEASURE(3000.)` is a length) or of a quantity
//! (`IfcQuantityArea` is an area). Values without a kind (labels, counts,
//! ratios, booleans) have no unit.

use crate::{FxMap, Model, Value};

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
            let name = a.get(2)?.as_str()?.into_owned();
            Some((t, conversion_name(&name)))
        }
        "IFCDERIVEDUNIT" => {
            let t = a.get(1).and_then(|v| v.as_enum()).unwrap_or("USERDEFINED").to_string();
            let (mut num, mut den) = (Vec::new(), Vec::new());
            for el in a.first()?.as_refs() {
                let ea = m.get(el)?.args().ok()?;
                let (_, sym) = named_unit_depth(m, ea.first()?.as_ref()?, depth + 1)?;
                let exp = ea.get(1)?.as_int()?;
                let part = |n: i64| if n == 1 { sym.clone() } else { format!("{sym}{}", superscript(n)) };
                if exp > 0 {
                    num.push(part(exp));
                } else if exp < 0 {
                    den.push(part(-exp));
                }
            }
            let num = if num.is_empty() { "1".to_string() } else { num.join("·") };
            let s = match den.len() {
                0 => num,
                1 => format!("{num}/{}", den[0]),
                _ => format!("{num}/({})", den.join("·")),
            };
            Some((t, s))
        }
        "IFCMONETARYUNIT" => {
            let c = a.first()?;
            let s = c.as_str().map(|s| s.into_owned()).or_else(|| c.as_enum().map(str::to_string))?;
            Some(("MONETARYUNIT".into(), s))
        }
        _ => None,
    }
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
}
