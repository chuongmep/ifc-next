//! Several models in one space: where each stands when their files put them at
//! different places on the map.

use ifcnext::georef::MapPosition;
use ifcnext::math::{Transform, V3};
use ifcnext::Model;

/// How models that say where they are on the map are compared.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Coordinates {
    /// By their places on the map, when all of them have one in the same coordinate reference
    /// system. Points of the report are in the coordinates of the first model.
    #[default]
    Map,
    /// By their own coordinates, as if they had no place on the map.
    Model,
}

impl Coordinates {
    /// `map` or `model`; nothing: the default.
    pub fn parse(name: Option<&str>) -> Result<Coordinates, String> {
        match name.map(str::to_ascii_lowercase).as_deref() {
            None | Some("map") => Ok(Coordinates::Map),
            Some("model") => Ok(Coordinates::Model),
            Some(x) => Err(format!("unknown coordinates {x:?} (map or model)")),
        }
    }
}

/// How each model is moved before it is compared, and what to say about it.
pub(crate) struct Placement {
    /// Per model; `None`: not at all.
    pub(crate) moves: Vec<Option<Transform>>,
    pub(crate) warnings: Vec<String>,
}

/// How far `t` moves the point where a model begins, in metres.
fn moved(t: &Transform) -> f64 {
    // what it does 1 km away shows a turn, too
    let at = |p: V3| (t.point(p) - p).len();
    at(V3::ZERO).max(at(V3::X * 1e3))
}

pub(crate) fn place(models: &[(&str, &Model)], coordinates: Coordinates) -> Placement {
    let mut out = Placement { moves: vec![None; models.len()], warnings: vec![] };
    if models.len() < 2 {
        return out;
    }
    let positions: Vec<Option<MapPosition>> = models.iter().map(|(_, m)| MapPosition::of(m)).collect();
    if positions.iter().all(Option::is_none) {
        return out;
    }
    let names = |has: bool| {
        let named: Vec<&str> = models.iter().zip(&positions).filter(|(_, p)| p.is_some() == has).map(|((name, _), _)| *name).collect();
        named.join(", ")
    };
    let as_they_are = "the models were compared in their own coordinates, so clashes may be missing or wrong if they do not share one origin";
    if positions.iter().any(Option::is_none) {
        out.warnings.push(format!("only some models say where they are on the map ({} do, {} do not): {as_they_are}", names(true), names(false)));
        return out;
    }
    let positions: Vec<MapPosition> = positions.into_iter().flatten().collect();
    let first = &positions[0];
    if let Some(i) = positions.iter().position(|p| !p.same_crs(first)) {
        let crs = |p: &MapPosition| p.crs.clone().unwrap_or_else(|| "one without a name".into());
        out.warnings.push(format!("{} and {} use different coordinate reference systems ({} and {}): {as_they_are}", models[0].0, models[i].0, crs(first), crs(&positions[i])));
        return out;
    }
    let (Some(to_first), true) = (first.to_map.and_then(|t| t.inverse()), positions.iter().all(|p| p.to_map.is_some())) else {
        // latitude and longitude: the same place, or one that cannot be compared
        out.warnings.push(format!("the place of a model is given as latitude and longitude, which clash detection does not convert: {as_they_are}"));
        return out;
    };
    for (i, p) in positions.iter().enumerate().skip(1) {
        let Some(t) = p.to_map.map(|t| to_first.mul(&t)) else { continue };
        let far = moved(&t);
        // a tenth of a millimetre at 1 km is the rounding of the file
        if far < 1e-4 {
            continue;
        }
        let ((name, _), (first, _)) = (models[i], models[0]);
        let place = |how: &str| format!("{name} has another place on the map than {first} ({:.3} m from its origin{}): {how}", t.t.len(), turn(&t));
        if coordinates == Coordinates::Map {
            out.warnings.push(place(&format!("it was moved there, and points are in the coordinates of {first}")));
            out.moves[i] = Some(t);
        } else {
            out.warnings.push(place(as_they_are));
        }
    }
    out
}

/// The angle a move turns by, as text; nothing when it does not.
fn turn(t: &Transform) -> String {
    let angle = t.x.y.atan2(t.x.x).to_degrees();
    if angle.abs() < 1e-4 { String::new() } else { format!(", turned by {angle:.3}°") }
}
