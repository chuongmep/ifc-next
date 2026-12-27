//! Where a model stands on the map: its `IfcMapConversion` (IFC4 and later), its
//! `IfcRigidOperation` (IFC4X3) or, in IFC2X3, the property set `ePSet_MapConversion`.

use crate::geom::Kernel;
use crate::math::{v3, Transform, V3};
use crate::{units, FxMap, Model, Value};
use rayon::prelude::*;

/// The place of a model on the map.
#[derive(Clone, Debug, PartialEq)]
pub struct MapPosition {
    /// The entity that gives it.
    pub id: u64,
    /// Its type, or `ePSet_MapConversion`.
    pub source: String,
    /// The name of the coordinate reference system, e.g. `EPSG:25832`.
    pub crs: Option<String>,
    /// From model coordinates to east, north and height, all in metres. `None` when the
    /// file gives latitude and longitude, which have no such map.
    pub to_map: Option<Transform>,
}

/// Coordinate reference systems with the same name are the same one, whatever its case and spaces.
fn crs_key(name: &Option<String>) -> Option<String> {
    name.as_ref().map(|n| n.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_uppercase())
}

/// A number, typed (`IFCLENGTHMEASURE(5.)`) or not.
fn number(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Typed(_, inner) => number(Some(inner)),
        v => v.as_f64().filter(|x| x.is_finite()),
    }
}

fn text(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::Typed(_, inner) => text(Some(inner)),
        v => v.as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
    }
}

/// What a conversion says, in the unit of the map.
struct Conversion {
    offset: V3,
    /// Direction of the model's x axis on the map.
    x_axis: (f64, f64),
    scale: Option<f64>,
    /// Further factors of the three axes (IfcMapConversionScaled).
    factors: V3,
    /// Metres in one unit of the map.
    map_unit: f64,
}

impl Conversion {
    /// From metres in the model to metres on the map. `model_unit`: metres in one unit of the model.
    fn to_map(&self, model_unit: f64) -> Transform {
        let (x, y) = self.x_axis;
        let length = x.hypot(y);
        let (cos, sin) = if length > 1e-12 { (x / length, y / length) } else { (1.0, 0.0) };
        // The scale turns units of the model into units of the map: 0.001 from millimetres to
        // metres. Files that leave it out, or give 1 there, still mean the same size.
        let size = |s: f64| s * self.map_unit / model_unit;
        let near = |s: f64| (0.9..1.1).contains(&s);
        let scale = match self.scale.filter(|s| *s > 0.0) {
            Some(s) if near(size(s)) || !near(s) => size(s),
            Some(s) => s,
            None => 1.0,
        };
        let f = self.factors * scale;
        Transform { x: v3(cos, sin, 0.0) * f.x, y: v3(-sin, cos, 0.0) * f.y, z: v3(0.0, 0.0, f.z), t: self.offset * self.map_unit }
    }
}

impl MapPosition {
    /// The position the file gives, if any. One at 0, 0 without a turn is none: programs
    /// write it when nobody has set the position.
    pub fn of(m: &Model) -> Option<MapPosition> {
        let (model_unit, _) = Kernel::units(m);
        let found = from_operation(m, model_unit).or_else(|| from_property_set(m, model_unit))?;
        let unset = |t: &Transform| t.t.x == 0.0 && t.t.y == 0.0 && (t.x - V3::X).len() < 1e-9 && (t.y - V3::Y).len() < 1e-9;
        (!found.to_map.as_ref().is_some_and(unset)).then_some(found)
    }

    /// Whether both use the same coordinate reference system, as far as the files say.
    pub fn same_crs(&self, o: &MapPosition) -> bool {
        crs_key(&self.crs) == crs_key(&o.crs)
    }

    /// East, north and height of the model's origin, in metres.
    pub fn origin(&self) -> Option<V3> {
        self.to_map.map(|t| t.t)
    }

    /// The angle from east to the model's x axis, counter-clockwise, in degrees.
    pub fn rotation(&self) -> Option<f64> {
        self.to_map.map(|t| t.x.y.atan2(t.x.x).to_degrees())
    }
}

fn from_operation(m: &Model, model_unit: f64) -> Option<MapPosition> {
    let kinds = ["IFCMAPCONVERSION", "IFCMAPCONVERSIONSCALED", "IFCRIGIDOPERATION"];
    let all: Vec<_> = kinds.iter().flat_map(|k| m.by_type(k)).filter_map(|e| Some((e.id(), e.type_name().to_string(), e.args().ok()?))).collect();
    // a file may give one for plans, too
    let of_model = |a: &[Value]| {
        let context = a.first()?.as_ref().and_then(|c| m.get(c))?.args().ok()?;
        Some(context.get(1)?.as_str()?.eq_ignore_ascii_case("Model"))
    };
    let (id, ty, a) = all.iter().find(|(_, _, a)| of_model(a) == Some(true)).or(all.first())?;
    let crs = a.get(1).and_then(Value::as_ref).and_then(|c| m.get(c));
    let crs_args = crs.as_ref().and_then(|c| c.args().ok()).unwrap_or_default();
    let name = text(crs_args.first());
    let number_at = |i: usize| number(a.get(i));
    // on a globe, not on a map: angles
    let angles = crs.as_ref().is_some_and(|c| c.type_name() == "IFCGEOGRAPHICCRS") || matches!(a.get(2), Some(Value::Typed(t, _)) if String::from_utf8_lossy(t).to_ascii_uppercase().contains("ANGLE"));
    let map_unit = crs_args.get(6).and_then(Value::as_ref).and_then(|u| units::si_scale(m, u)).map_or(model_unit, |s| s.factor);
    let conversion = Conversion {
        offset: v3(number_at(2).unwrap_or(0.0), number_at(3).unwrap_or(0.0), number_at(4).unwrap_or(0.0)),
        x_axis: if ty == "IFCRIGIDOPERATION" { (1.0, 0.0) } else { (number_at(5).unwrap_or(1.0), number_at(6).unwrap_or(0.0)) },
        scale: if ty == "IFCRIGIDOPERATION" { None } else { number_at(7) },
        factors: if ty == "IFCMAPCONVERSIONSCALED" { v3(number_at(8).unwrap_or(1.0), number_at(9).unwrap_or(1.0), number_at(10).unwrap_or(1.0)) } else { v3(1.0, 1.0, 1.0) },
        map_unit,
    };
    Some(MapPosition { id: *id, source: ty.clone(), crs: name, to_map: (!angles).then(|| conversion.to_map(model_unit)) })
}

/// IFC2X3 has no entity for it: buildingSMART proposed two property sets on the site.
fn from_property_set(m: &Model, model_unit: f64) -> Option<MapPosition> {
    if !m.schema().to_ascii_uppercase().starts_with("IFC2X") {
        return None;
    }
    let set = |name: &str| {
        m.par_by_type("IFCPROPERTYSET").find_map_first(|e| {
            // most sets are others: look before reading
            let raw = e.raw_args();
            let named = |underscore: usize| raw.get(underscore.checked_sub(5)?..)?.get(..name.len()).map(|w| w.eq_ignore_ascii_case(name.as_bytes()));
            if !memchr::memchr_iter(b'_', raw).any(|i| named(i) == Some(true)) {
                return None;
            }
            let a = e.args().ok()?;
            if !a.get(2)?.as_str()?.eq_ignore_ascii_case(name) {
                return None;
            }
            let values: FxMap<String, Value> = a.get(4)?.as_list()?.iter().filter_map(|p| {
                let p = m.get(p.as_ref()?)?.args().ok()?;
                Some((p.first()?.as_str()?.to_ascii_lowercase(), p.get(2)?.clone()))
            }).collect();
            Some((e.id(), values))
        })
    };
    let (id, values) = set("ePSet_MapConversion")?;
    let (_, crs) = set("ePSet_ProjectedCRS").unwrap_or_default();
    let value = |k: &str| number(values.get(k));
    let map_unit = match text(crs.get("mapunit")).map(|u| u.to_ascii_lowercase()) {
        Some(u) if u == "m" || u.starts_with("met") => 1.0,
        Some(u) if u.contains("survey") => 1200.0 / 3937.0,
        Some(u) if u == "ft" || u.starts_with("foot") || u.starts_with("feet") => 0.3048,
        _ => model_unit,
    };
    let conversion = Conversion {
        offset: v3(value("eastings")?, value("northings")?, value("orthogonalheight").unwrap_or(0.0)),
        x_axis: (value("xaxisabscissa").unwrap_or(1.0), value("xaxisordinate").unwrap_or(0.0)),
        scale: value("scale"),
        factors: v3(1.0, 1.0, 1.0),
        map_unit,
    };
    Some(MapPosition { id, source: "ePSet_MapConversion".into(), crs: text(crs.get("name")), to_map: Some(conversion.to_map(model_unit)) })
}
