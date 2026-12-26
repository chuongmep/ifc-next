//! Unit conversion for `convert(value, to)` and `convert(value, from, to)`.
//!
//! Units are matched without case, spaces, dots or plural `s`; `²` / `³`
//! and `^2` / `^3` are the same as `2` / `3`. A value without a `from` unit
//! is in the project's unit of the kind of `to` (the model's
//! `IfcUnitAssignment`), or the SI unit when the model has none.

/// Kinds of quantity, with the IFC unit type that gives the project's unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dim {
    Length,
    Area,
    Volume,
    Angle,
    Mass,
    Time,
}

impl Dim {
    /// The IFC unit type (`LENGTHUNIT`) of this kind.
    pub fn ifc_unit_type(self) -> &'static str {
        match self {
            Dim::Length => "LENGTHUNIT",
            Dim::Area => "AREAUNIT",
            Dim::Volume => "VOLUMEUNIT",
            Dim::Angle => "PLANEANGLEUNIT",
            Dim::Mass => "MASSUNIT",
            Dim::Time => "TIMEUNIT",
        }
    }
    /// Name for messages.
    pub fn name(self) -> &'static str {
        match self {
            Dim::Length => "length",
            Dim::Area => "area",
            Dim::Volume => "volume",
            Dim::Angle => "angle",
            Dim::Mass => "mass",
            Dim::Time => "time",
        }
    }
}

/// `(names, kind, size in SI units)`.
const UNITS: &[(&[&str], Dim, f64)] = &[
    (&["mm", "millimeter", "millimetre"], Dim::Length, 1e-3),
    (&["cm", "centimeter", "centimetre"], Dim::Length, 1e-2),
    (&["dm", "decimeter", "decimetre"], Dim::Length, 1e-1),
    (&["m", "meter", "metre"], Dim::Length, 1.0),
    (&["km", "kilometer", "kilometre"], Dim::Length, 1e3),
    (&["in", "inch", "inche", "\""], Dim::Length, 0.0254),
    (&["ft", "foot", "feet", "'"], Dim::Length, 0.3048),
    (&["yd", "yard"], Dim::Length, 0.9144),
    (&["mi", "mile"], Dim::Length, 1609.344),
    (&["mm2", "sqmm", "squaremillimeter", "squaremillimetre"], Dim::Area, 1e-6),
    (&["cm2", "sqcm", "squarecentimeter", "squarecentimetre"], Dim::Area, 1e-4),
    (&["m2", "sqm", "squaremeter", "squaremetre"], Dim::Area, 1.0),
    (&["ha", "hectare"], Dim::Area, 1e4),
    (&["ac", "acre"], Dim::Area, 4046.8564224),
    (&["yd2", "sqyd", "squareyard"], Dim::Area, 0.83612736),
    (&["km2", "squarekilometer", "squarekilometre"], Dim::Area, 1e6),
    (&["in2", "sqin", "squareinch", "squareinche"], Dim::Area, 0.00064516),
    (&["ft2", "sqft", "squarefoot", "squarefeet"], Dim::Area, 0.09290304),
    (&["mm3", "cubicmillimeter", "cubicmillimetre"], Dim::Volume, 1e-9),
    (&["cm3", "cubiccentimeter", "cubiccentimetre", "ml", "milliliter", "millilitre"], Dim::Volume, 1e-6),
    (&["l", "liter", "litre", "dm3"], Dim::Volume, 1e-3),
    (&["m3", "cubicmeter", "cubicmetre"], Dim::Volume, 1.0),
    (&["in3", "cubicinch", "cubicinche"], Dim::Volume, 1.6387064e-5),
    (&["ft3", "cubicfoot", "cubicfeet"], Dim::Volume, 0.028316846592),
    (&["yd3", "cubicyard"], Dim::Volume, 0.764554857984),
    (&["rad", "radian"], Dim::Angle, 1.0),
    (&["deg", "degree", "°"], Dim::Angle, std::f64::consts::PI / 180.0),
    (&["g", "gram", "gramme"], Dim::Mass, 1e-3),
    (&["kg", "kilogram", "kilogramme"], Dim::Mass, 1.0),
    (&["t", "tonne", "ton"], Dim::Mass, 1e3),
    (&["lb", "pound"], Dim::Mass, 0.45359237),
    (&["s", "sec", "second"], Dim::Time, 1.0),
    (&["min", "minute"], Dim::Time, 60.0),
    (&["h", "hr", "hour"], Dim::Time, 3600.0),
    (&["day"], Dim::Time, 86400.0),
];

/// Canonical spelling of a unit name for lookup.
fn canon(name: &str) -> String {
    let mut s: String = name.trim().to_lowercase().replace('²', "2").replace('³', "3").replace("^2", "2").replace("^3", "3");
    s.retain(|c| !c.is_whitespace() && c != '.' && c != '_');
    s
}

/// Kind and SI size of a unit name (`mm`, `m²`, `square feet`, `°`).
pub fn unit(name: &str) -> Option<(Dim, f64)> {
    let c = canon(name);
    let find = |c: &str| UNITS.iter().find(|u| u.0.contains(&c)).map(|u| (u.1, u.2));
    // plural `s` (`meters`, `inches`, `feet` is listed), but not `s` alone (seconds)
    find(&c).or_else(|| if c.len() > 2 { c.strip_suffix('s').and_then(find) } else { None })
}

/// The name `symbol` of a unit of the file, when it says the same as `factor`, the SI units
/// in one as the file defines it: then the name is more exact (files write a degree as
/// 0.01745). A `TON` of 907 kg is not the tonne of that name, and `Mg` is no name known here.
pub fn by_name(symbol: &str, kind: Dim, factor: f64) -> bool {
    unit(symbol).is_some_and(|(dim, named)| dim == kind && (named / factor - 1.0).abs() < 1e-3)
}

/// Convert `v` from unit `from` to unit `to`.
pub fn convert(v: f64, from: &str, to: &str) -> Result<f64, String> {
    let (df, f) = unit(from).ok_or_else(|| format!("unknown unit {from:?}"))?;
    let (dt, t) = unit(to).ok_or_else(|| format!("unknown unit {to:?}"))?;
    if df != dt {
        return Err(format!("cannot convert {} ({from}) to {} ({to})", df.name(), dt.name()));
    }
    Ok(v * f / t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
    }

    #[test]
    fn conversions() {
        assert!(close(convert(2133.6, "mm", "in").unwrap(), 84.0));
        assert!(close(convert(1.0, "ft", "mm").unwrap(), 304.8));
        assert!(close(convert(1.0, "m²", "ft2").unwrap(), 10.763910416709722));
        assert!(close(convert(1.0, "m^3", "L").unwrap(), 1000.0));
        assert!(close(convert(180.0, "°", "rad").unwrap(), std::f64::consts::PI));
        assert!(close(convert(3.0, "Meters", "cm").unwrap(), 300.0));
        assert!(close(convert(2.0, "square feet", "sqin").unwrap(), 288.0));
        assert!(close(convert(1.0, "h", "min").unwrap(), 60.0));
        assert!(close(convert(5.0, "inches", "in").unwrap(), 5.0));
        assert!(close(convert(1.0, "t", "kg").unwrap(), 1000.0));
        assert!(convert(1.0, "mm", "kg").unwrap_err().contains("cannot convert length"));
        assert!(convert(1.0, "parsec", "m").unwrap_err().contains("unknown unit"));
        assert_eq!(unit("s"), Some((Dim::Time, 1.0)));
        assert_eq!(unit("ms"), None, "`ms` is not metres");
    }
}
