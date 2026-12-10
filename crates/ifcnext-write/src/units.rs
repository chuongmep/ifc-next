//! The project length unit.

/// Project length unit. Coordinates and lengths passed to the writer are in
/// this unit; areas and volumes are always m² and m³, masses kg.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum LengthUnit {
    /// Metre (the default).
    #[default]
    Metre,
    /// Centimetre.
    Centimetre,
    /// Millimetre.
    Millimetre,
    /// Foot (0.3048 m).
    Foot,
    /// Inch (0.0254 m).
    Inch,
}

impl LengthUnit {
    /// Parse a unit name or symbol (`m`, `mm`, `millimetre`, `ft`, `inch`, ...), case-insensitive.
    pub fn parse(s: &str) -> Option<LengthUnit> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "m" | "metre" | "meter" | "metres" | "meters" => LengthUnit::Metre,
            "cm" | "centimetre" | "centimeter" => LengthUnit::Centimetre,
            "mm" | "millimetre" | "millimeter" | "millimetres" | "millimeters" => LengthUnit::Millimetre,
            "ft" | "foot" | "feet" => LengthUnit::Foot,
            "in" | "inch" | "inches" => LengthUnit::Inch,
            _ => return None,
        })
    }
    /// Metres per unit.
    pub fn metres(self) -> f64 {
        match self {
            LengthUnit::Metre => 1.0,
            LengthUnit::Centimetre => 0.01,
            LengthUnit::Millimetre => 0.001,
            LengthUnit::Foot => 0.3048,
            LengthUnit::Inch => 0.0254,
        }
    }
}
