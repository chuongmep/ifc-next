//! High-level building operations (`wall`, `slab`, `space`, `column`, `beam`,
//! `box`). Each one expands into an ordinary `element` request: the geometry
//! becomes profile extrusions, base quantities and common properties are
//! computed, and wall openings become `IfcOpeningElement`s filled with doors
//! and windows. The expansion is pure (JSON in, JSON out), so the C ABI, the
//! CLI, the MCP server and every SDK share it.
//!
//! Conventions: lengths are in the writer's length unit; heights (`base`,
//! `elevation`, `sill`, z of `beam` / `box`) are relative to the storey's
//! elevation; areas are written in m² and volumes in m³.

use crate::args::{list, optional_number, point, positive};
use crate::placement::{cross, dot, norm};
use crate::{Error, Result};
use serde_json::{json, Map, Value as Json};

/// Operations this module expands.
pub const OPS: &[&str] = &["wall", "slab", "space", "column", "beam", "box"];

/// Request keys consumed by the expansion (everything else passes through to `element`).
const CONSUMED: &[&str] = &[
    "op", "start", "end", "thickness", "height", "base", "extend_start", "extend_end", "external", "load_bearing", "openings", "outline", "rect", "holes", "elevation", "at", "width", "depth",
    "diameter", "rotation", "justify", "min", "max",
];

fn err<T>(m: impl Into<String>) -> Result<T> {
    Err(Error::refused(m.into()))
}

fn get_point<const N: usize>(v: &Json, k: &str, op: &str) -> Result<[f64; N]> {
    point(v.get(k).ok_or_else(|| Error::refused(format!("{op} needs {k:?}")))?, &format!("{op}.{k}"))
}
fn polygon(v: &Json, what: &str) -> Result<Vec<[f64; 2]>> {
    let a = v.as_array().ok_or_else(|| Error::refused(format!("{what} must be an array of [x,y] points")))?;
    let mut pts: Vec<[f64; 2]> = a.iter().map(|p| point::<2>(p, what)).collect::<Result<_>>()?;
    if pts.len() > 1 && pts[0] == pts[pts.len() - 1] {
        pts.pop();
    }
    if pts.len() < 3 {
        return err(format!("{what} needs at least 3 points"));
    }
    // round a point it crosses at, an outline turns the other way: its parts take each other
    // away in one sum and not in the other
    let (sum, inside) = (area(&pts), area_left(&pts, &[]));
    let largest = |of: &dyn Fn(&[f64; 2]) -> f64| pts.iter().map(of).fold(0.0, f64::max);
    let size = largest(&|p| (p[0] - pts[0][0]).abs().max((p[1] - pts[0][1]).abs()));
    if inside <= size * largest(&|p| p[0].abs().max(p[1].abs())) * AREA_EPS {
        return err(format!("{what} has no area: its points are on one line"));
    }
    if (sum - inside).abs() > inside * CROSSING_EPS {
        return err(format!("{what} crosses itself: list the corners in the order they are met going round"));
    }
    Ok(pts)
}
/// `outline` or `rect` (`[x0,y0,x1,y1]`).
fn footprint(v: &Json, op: &str) -> Result<Vec<[f64; 2]>> {
    if let Some(o) = v.get("outline").filter(|o| !o.is_null()) {
        return polygon(o, &format!("{op}.outline"));
    }
    if let Some(r) = v.get("rect").filter(|o| !o.is_null()) {
        let [x0, y0, x1, y1] = point::<4>(r, &format!("{op}.rect"))?;
        if x0 == x1 || y0 == y1 {
            return err(format!("{op}.rect has no area"));
        }
        let (a, b) = (x0.min(x1), x0.max(x1));
        let (c, d) = (y0.min(y1), y0.max(y1));
        return Ok(vec![[a, c], [b, c], [b, d], [a, d]]);
    }
    err(format!("{op} needs \"outline\" ([[x,y],...]) or \"rect\" ([x0,y0,x1,y1])"))
}
fn area(p: &[[f64; 2]]) -> f64 {
    // from the first point: on map coordinates the products would lose the digits that count
    let at = |i: usize| [p[i % p.len()][0] - p[0][0], p[i % p.len()][1] - p[0][1]];
    (0..p.len()).map(|i| at(i)[0] * at(i + 1)[1] - at(i + 1)[0] * at(i)[1]).sum::<f64>().abs() / 2.0
}
/// The part of `outer` that none of `holes` takes away. Holes may overlap each other
/// and reach over the outline: what they share counts once, what is outside not at all.
fn area_left(outer: &[[f64; 2]], holes: &[Vec<[f64; 2]>]) -> f64 {
    let rings: Vec<&[[f64; 2]]> = std::iter::once(outer).chain(holes.iter().map(Vec::as_slice)).collect();
    let edges: Vec<(usize, [f64; 2], [f64; 2])> = rings.iter().enumerate().flat_map(|(i, r)| (0..r.len()).map(move |k| (i, r[k], r[(k + 1) % r.len()]))).collect();
    // between two of these heights no edge starts, ends or crosses another
    let mut heights: Vec<f64> = rings.iter().flat_map(|r| r.iter().map(|p| p[1])).collect();
    for (i, (_, a, b)) in edges.iter().enumerate() {
        for (_, c, d) in &edges[i + 1..] {
            let (u, v, w) = ([b[0] - a[0], b[1] - a[1]], [d[0] - c[0], d[1] - c[1]], [c[0] - a[0], c[1] - a[1]]);
            let across = u[0] * v[1] - u[1] * v[0];
            let t = (w[0] * v[1] - w[1] * v[0]) / across;
            if across != 0.0 && t > 0.0 && t < 1.0 {
                heights.push(a[1] + u[1] * t);
            }
        }
    }
    heights.sort_unstable_by(f64::total_cmp);
    heights.dedup();
    // in such a strip everything is a trapezoid: its width half way up, times its height
    let strip = |y: &[f64]| {
        let mid = (y[0] + y[1]) / 2.0;
        let mut cuts: Vec<(f64, usize)> = edges.iter().filter(|(_, a, b)| (a[1] > mid) != (b[1] > mid)).map(|&(i, a, b)| (a[0] + (b[0] - a[0]) * (mid - a[1]) / (b[1] - a[1]), i)).collect();
        cuts.sort_unstable_by(|p, q| p.0.total_cmp(&q.0));
        let mut inside = vec![false; rings.len()];
        let mut width = 0.0;
        for pair in cuts.windows(2) {
            inside[pair[0].1] ^= true;
            if inside[0] && !inside[1..].contains(&true) {
                width += pair[1].0 - pair[0].0;
            }
        }
        width * (y[1] - y[0])
    };
    heights.windows(2).map(strip).sum()
}
fn perimeter(p: &[[f64; 2]]) -> f64 {
    let n = p.len();
    (0..n).map(|i| ((p[(i + 1) % n][0] - p[i][0]).powi(2) + (p[(i + 1) % n][1] - p[i][1]).powi(2)).sqrt()).sum()
}
/// `x` with six decimals, or with six digits when it is small: a rod of 6 mm by 100 mm
/// has 0.00000282743 m³, not 0.000003.
fn round6(x: f64) -> f64 {
    let decimals = if x == 0.0 || !x.is_finite() { 6 } else { (5 - x.abs().log10().floor() as i32).clamp(6, 300) };
    // written and read, so that it is the shortest number: 1e-7, not 9.999999999999999e-8
    format!("{x:.*}", decimals as usize).parse().unwrap_or(x)
}
fn area_quantity(x: f64) -> Json {
    json!({"type": "area", "value": round6(x)})
}
fn volume_quantity(x: f64) -> Json {
    json!({"type": "volume", "value": round6(x)})
}

/// The base quantities `ours` of an element of `class`, in the set IFC has for the class
/// (`Qto_SlabBaseQuantities`), with the names it has there: a roof has no volume. What the
/// standard has no place for goes into `BaseQuantities`, since names that begin
/// with `Qto_` are reserved.
fn base_quantities(class: &str, ours: Json) -> Json {
    let upper = class.to_ascii_uppercase();
    let family = upper.trim_end_matches("STANDARDCASE").trim_end_matches("ELEMENTEDCASE");
    // the set, and our name and its own for each quantity; none: as they are
    let (set, names): (&str, &[(&str, &str)]) = match family {
        "IFCWALL" => ("Qto_WallBaseQuantities", &[]),
        "IFCSLAB" => ("Qto_SlabBaseQuantities", &[]),
        "IFCPLATE" => ("Qto_PlateBaseQuantities", &[]),
        "IFCCOLUMN" => ("Qto_ColumnBaseQuantities", &[]),
        "IFCBEAM" => ("Qto_BeamBaseQuantities", &[]),
        "IFCMEMBER" => ("Qto_MemberBaseQuantities", &[]),
        "IFCPILE" => ("Qto_PileBaseQuantities", &[]),
        "IFCROOF" => ("Qto_RoofBaseQuantities", &[("GrossArea", "GrossArea"), ("NetArea", "NetArea")]),
        "IFCCOVERING" => ("Qto_CoveringBaseQuantities", &[("Width", "Width"), ("GrossArea", "GrossArea"), ("NetArea", "NetArea")]),
        // its width is measured in plan
        "IFCFOOTING" => ("Qto_FootingBaseQuantities", &[("Width", "Height"), ("GrossVolume", "GrossVolume"), ("NetVolume", "NetVolume")]),
        _ => return json!({"BaseQuantities": ours}),
    };
    if names.is_empty() {
        return json!({set: ours});
    }
    let (mut standard, mut rest) = (Map::new(), Map::new());
    for (k, v) in ours.as_object().into_iter().flatten() {
        match names.iter().find(|n| n.0 == k) {
            Some((_, name)) => standard.insert(name.to_string(), v.clone()),
            None => rest.insert(k.clone(), v.clone()),
        };
    }
    json!({set: standard, "BaseQuantities": rest})
}

/// `ours` with `user` on top, two levels deep (set name → property → value).
fn merge_sets(ours: Json, user: Option<&Json>) -> Json {
    let mut out = match ours {
        Json::Object(m) => m,
        _ => Map::new(),
    };
    if let Some(Json::Object(u)) = user {
        for (set, props) in u {
            match (out.get_mut(set), props) {
                (Some(Json::Object(dst)), Json::Object(src)) => {
                    for (k, v) in src {
                        dst.insert(k.clone(), v.clone());
                    }
                }
                _ => {
                    out.insert(set.clone(), props.clone());
                }
            }
        }
    }
    Json::Object(out)
}

/// The pass-through part of a request (names, storey, material, psets, ...).
fn base_request(req: &Json, class: &str) -> Map<String, Json> {
    let mut m: Map<String, Json> = req.as_object().cloned().unwrap_or_default();
    for k in CONSUMED {
        m.remove(*k);
    }
    m.entry("class").or_insert_with(|| json!(class));
    m
}

fn class_of(request: &Map<String, Json>) -> &str {
    request.get("class").and_then(Json::as_str).unwrap_or_default()
}

fn element_request(mut m: Map<String, Json>, req: &Json, extrusions: Vec<Json>, psets: Json, quantities: Json) -> Json {
    let mut ex = extrusions;
    if let Some(Json::Array(more)) = req.get("extrusions") {
        ex.extend(more.iter().cloned());
    }
    m.insert("extrusions".into(), Json::Array(ex));
    m.insert("psets".into(), merge_sets(psets, req.get("psets")));
    m.insert("quantities".into(), merge_sets(quantities, req.get("quantities")));
    Json::Object(m)
}

fn rect_extrusion(w: f64, d: f64, origin: [f64; 3], x_axis: [f64; 3], height: f64) -> Json {
    json!({"profile": {"type": "rectangle", "x": w, "y": d}, "depth": height,
           "position": {"origin": origin, "x_axis": x_axis, "z_axis": [0.0, 0.0, 1.0]}})
}

/// Openings are cut this many times deeper than the wall is thick, so that
/// they pass through it cleanly.
const OPENING_DEPTH: f64 = 1.2;
/// Default thickness of a door / window panel, as a fraction of the wall's.
const DOOR_PANEL: f64 = 0.25;
const WINDOW_PANEL: f64 = 0.15;
/// Default colours of doors, windows and spaces (without a material).
const DOOR_COLOR: &str = "#8B5A2B";
const WINDOW_COLOR: &str = "#9CC9E888";
const SPACE_COLOR: &str = "#7FD3FF33";
/// Tolerance of the "opening inside the wall" checks and of "vertical beam".
const EPS: f64 = 1e-9;

/// An outline has no area below this part of its size times its coordinates: rounding.
const AREA_EPS: f64 = 1e-14;
/// The two sums of the area of an outline that does not cross itself differ by less.
const CROSSING_EPS: f64 = 1e-6;

/// Area and volume of one length unit, in m² and m³.
#[derive(Clone, Copy)]
struct Scale {
    m2: f64,
    m3: f64,
}

/// Expand a high-level op into an `element` request. `elev` is the storey
/// elevation, `m` the length unit in metres.
pub fn expand(op: &str, req: &Json, elev: f64, m: f64) -> Result<Json> {
    // merged into what the operation computes: anything else would be dropped
    list(req, "extrusions")?;
    for key in ["psets", "quantities"] {
        if req.get(key).is_some_and(|v| !v.is_null() && !v.is_object()) {
            return err(format!("{key} must be an object"));
        }
    }
    let s = Scale { m2: m * m, m3: m * m * m };
    match op {
        "wall" => wall(req, elev, s),
        "slab" => slab(req, elev, s),
        "space" => space(req, elev, s),
        "column" => column(req, elev, s),
        "beam" => beam(req, elev, s),
        "box" => cuboid(req, elev),
        _ => err(format!("unknown building operation {op:?}")),
    }
}

/// What an operation that was done has asked for in vain, as warnings.
pub fn doubtful(op: &str, req: &Json) -> Vec<String> {
    let number = |v: &Json, k: &str| optional_number(v, k).ok().flatten().unwrap_or(0.0);
    match op {
        "slab" => {
            let (Ok(outer), Ok(holes)) = (footprint(req, "slab"), list(req, "holes")) else { return vec![] };
            let gross = area(&outer);
            let outside = |hole: &Json| polygon(hole, "hole").is_ok_and(|h| area_left(&outer, &[h]) >= gross * (1.0 - AREA_EPS));
            holes.iter().enumerate().filter(|(_, h)| outside(h)).map(|(i, _)| format!("slab.holes[{i}] is outside the slab and cuts nothing")).collect()
        }
        "wall" => {
            let (Ok(a), Ok(b), Ok(openings)) = (get_point::<2>(req, "start", op), get_point::<2>(req, "end", op), list(req, "openings")) else { return vec![] };
            let (from, to) = (-number(req, "extend_start"), (b[0] - a[0]).hypot(b[1] - a[1]) + number(req, "extend_end"));
            let beyond = |o: &Json| number(o, "offset") < from - EPS || number(o, "offset") + number(o, "width") > to + EPS;
            openings.iter().enumerate().filter(|(_, o)| beyond(o)).map(|(i, _)| format!("wall.openings[{i}] reaches over the end of the wall, which extend_start or extend_end makes shorter")).collect()
        }
        _ => vec![],
    }
}

/// A straight wall.
struct WallAxis {
    start: [f64; 2],
    /// Unit vector from start to end.
    direction: [f64; 3],
    length: f64,
    thickness: f64,
    height: f64,
    /// Height of its foot.
    base_z: f64,
}

impl WallAxis {
    /// The point `u` along the axis at height `z`.
    fn at(&self, u: f64, z: f64) -> [f64; 3] {
        [self.start[0] + self.direction[0] * u, self.start[1] + self.direction[1] * u, z]
    }
}

fn wall(req: &Json, elev: f64, s: Scale) -> Result<Json> {
    let a = get_point::<2>(req, "start", "wall")?;
    let b = get_point::<2>(req, "end", "wall")?;
    let t = optional_number(req, "thickness")?.or(optional_number(req, "width")?).ok_or_else(|| Error::refused("wall needs \"thickness\""))?;
    if t <= 0.0 {
        return err("wall: \"thickness\" must be positive");
    }
    let h = positive(req, "height", "wall")?;
    let base = optional_number(req, "base")?.unwrap_or(0.0);
    let (es, ee) = (optional_number(req, "extend_start")?.unwrap_or(0.0), optional_number(req, "extend_end")?.unwrap_or(0.0));
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = (dx * dx + dy * dy).sqrt();
    if len <= 0.0 {
        return err("wall: start and end are the same point");
    }
    let w = WallAxis { start: a, direction: [dx / len, dy / len, 0.0], length: len, thickness: t, height: h, base_z: elev + base };
    let body_len = len + es + ee;
    if body_len <= 0.0 {
        return err("wall: extend_start/extend_end leave no wall");
    }
    let body = rect_extrusion(body_len, t, w.at((len + ee - es) / 2.0, w.base_z), w.direction, h);
    let mut base_req = base_request(req, "IfcWall");
    if !base_req.contains_key("predefined_type") && base_req.get("class").and_then(Json::as_str).is_some_and(|c| c.eq_ignore_ascii_case("IfcWall")) {
        base_req.insert("predefined_type".into(), json!(if req.get("external").and_then(Json::as_bool) == Some(true) { "SOLIDWALL" } else { "STANDARD" }));
    }
    let mut openings = vec![];
    let mut cuts = vec![];
    for (i, o) in list(req, "openings")?.iter().enumerate() {
        let (opening, [u, z, width, height]) = wall_opening(&w, i, o, base_req.get("storey"), s)?;
        if u + width <= -es + EPS || u >= len + ee - EPS {
            return err(format!("wall.openings[{i}]: there is no wall at offset {u}: extend_start or extend_end cuts it off there"));
        }
        cuts.push(vec![[u, z], [u + width, z], [u + width, z + height], [u, z + height]]);
        openings.push(opening);
    }
    if !openings.is_empty() {
        base_req.insert("openings".into(), Json::Array(openings));
    }
    let mut common = Map::new();
    if let Some(x) = req.get("external").and_then(Json::as_bool) {
        common.insert("IsExternal".into(), json!(x));
    }
    if let Some(x) = req.get("load_bearing").and_then(Json::as_bool) {
        common.insert("LoadBearing".into(), json!(x));
    }
    let psets = if common.is_empty() { json!({}) } else { json!({"Pset_WallCommon": common}) };
    let gross = body_len * h;
    // side view, from the start of the axis: the extensions are part of the wall
    let net = area_left(&[[-es, 0.0], [len + ee, 0.0], [len + ee, h], [-es, h]], &cuts);
    let (m2, m3) = (s.m2, s.m3);
    let q = base_quantities(class_of(&base_req), json!({
        "Length": round6(body_len), "Width": t, "Height": h,
        "GrossSideArea": area_quantity(gross * m2), "NetSideArea": area_quantity(net * m2),
        "GrossVolume": volume_quantity(gross * t * m3), "NetVolume": volume_quantity(net * t * m3),
    }));
    Ok(element_request(base_req, req, vec![body], psets, q))
}

/// Opening `i` of a wall (`o`: offset, width, height, sill, kind, fill, ...):
/// the opening request, with its door / window fill, and what it cuts out of the side of
/// the wall: offset, sill, width and height.
fn wall_opening(w: &WallAxis, i: usize, o: &Json, storey: Option<&Json>, s: Scale) -> Result<(Json, [f64; 4])> {
    let what = format!("wall.openings[{i}]");
    let off = optional_number(o, "offset")?.ok_or_else(|| Error::refused(format!("{what} needs \"offset\" (from the wall start)")))?;
    let width = optional_number(o, "width")?.filter(|x| *x > 0.0).ok_or_else(|| Error::refused(format!("{what} needs a positive \"width\"")))?;
    let height = optional_number(o, "height")?.filter(|x| *x > 0.0).ok_or_else(|| Error::refused(format!("{what} needs a positive \"height\"")))?;
    let sill = optional_number(o, "sill")?.unwrap_or(0.0);
    if off < 0.0 || off + width > w.length + EPS {
        return err(format!("{what}: offset {off} + width {width} is outside the wall (length {})", round6(w.length)));
    }
    if sill < 0.0 || sill + height > w.height + EPS {
        return err(format!("{what}: sill {sill} + height {height} is outside the wall (height {})", w.height));
    }
    let kind = o.get("kind").and_then(Json::as_str).unwrap_or(if sill == 0.0 { "door" } else { "window" });
    let c = w.at(off + width / 2.0, w.base_z + sill);
    let mut req = json!({"extrusions": [rect_extrusion(width, w.thickness * OPENING_DEPTH, c, w.direction, height)]});
    if let Some(n) = o.get("name").and_then(Json::as_str) {
        req["name"] = json!(format!("{n} opening"));
    }
    let fill_spec = o.get("fill");
    let fill = match (kind, fill_spec) {
        (_, Some(Json::Bool(false))) | ("opening", None) | ("opening", Some(Json::Null)) => None,
        ("door" | "window", _) | ("opening", Some(Json::Object(_))) => Some(opening_fill(w, kind == "door", o, [width, height], c, storey, s)?),
        (k, _) => return err(format!("{what}: kind must be door, window or opening, not {k:?}")),
    };
    if let Some(f) = fill {
        req["fill"] = f;
    }
    Ok((req, [off, sill, width, height]))
}

/// The door (or window) filling an opening `size` (width, height) centred
/// at `c`; `o["fill"]`, when an object, overrides its fields.
fn opening_fill(w: &WallAxis, door: bool, o: &Json, size: [f64; 2], c: [f64; 3], storey: Option<&Json>, s: Scale) -> Result<Json> {
    let [width, height] = size;
    let panel = optional_number(o, "panel")?.unwrap_or(w.thickness * if door { DOOR_PANEL } else { WINDOW_PANEL });
    let class = if door { "IfcDoor" } else { "IfcWindow" };
    let mut f = json!({
        "class": class,
        "name": o.get("name").cloned().unwrap_or(json!(if door { "Door" } else { "Window" })),
        "predefined_type": if door { "DOOR" } else { "WINDOW" },
        "overall_width": width, "overall_height": height,
        "extrusions": [rect_extrusion(width, panel, c, w.direction, height)],
        "quantities": {format!("Qto_{}BaseQuantities", &class[3..]): {"Width": width, "Height": height, "Area": area_quantity(width * height * s.m2)}},
    });
    if let Some(st) = storey {
        f["storey"] = st.clone();
    }
    for k in ["material", "color", "type", "tag"] {
        if let Some(v) = o.get(k) {
            f[k] = v.clone();
        }
    }
    if f.get("material").is_none() && f.get("color").is_none() {
        f["color"] = json!(if door { DOOR_COLOR } else { WINDOW_COLOR });
    }
    if let Some(Json::Object(over)) = o.get("fill") {
        for (k, v) in over {
            f[k.as_str()] = v.clone();
        }
    }
    Ok(f)
}

fn slab(req: &Json, elev: f64, s: Scale) -> Result<Json> {
    let outer = footprint(req, "slab")?;
    let t = positive(req, "thickness", "slab")?;
    let top = elev + optional_number(req, "elevation")?.unwrap_or(0.0);
    let holes: Vec<Vec<[f64; 2]>> = match req.get("holes") {
        None | Some(Json::Null) => vec![],
        Some(Json::Array(a)) => a.iter().enumerate().map(|(i, h)| polygon(h, &format!("slab.holes[{i}]"))).collect::<Result<_>>()?,
        Some(_) => return err("slab.holes must be an array of polygons"),
    };
    let mut base_req = base_request(req, "IfcSlab");
    let class = base_req.get("class").and_then(Json::as_str).unwrap_or("IfcSlab").to_string();
    if class.eq_ignore_ascii_case("IfcSlab") && !base_req.contains_key("predefined_type") {
        base_req.insert("predefined_type".into(), json!("FLOOR"));
    }
    let gross = area(&outer);
    let net = if holes.is_empty() { gross } else { area_left(&outer, &holes) };
    if net <= gross * CROSSING_EPS {
        return err("slab.holes leave nothing of the slab");
    }
    let ex = json!({"profile": {"type": "polygon", "points": outer, "holes": holes}, "depth": t,
                    "position": {"origin": [0.0, 0.0, top - t]}});
    let (m2, m3) = (s.m2, s.m3);
    let q = base_quantities(&class, json!({
        "Width": t, "Perimeter": round6(perimeter(&outer)),
        "GrossArea": area_quantity(gross * m2), "NetArea": area_quantity(net * m2),
        "GrossVolume": volume_quantity(gross * t * m3), "NetVolume": volume_quantity(net * t * m3),
    }));
    Ok(element_request(base_req, req, vec![ex], json!({}), q))
}

fn space(req: &Json, elev: f64, s: Scale) -> Result<Json> {
    let outer = footprint(req, "space")?;
    let h = positive(req, "height", "space")?;
    let z0 = elev + optional_number(req, "base")?.unwrap_or(0.0);
    let mut base_req = base_request(req, "IfcSpace");
    base_req.insert("class".into(), json!("IfcSpace"));
    if !base_req.contains_key("color") && !base_req.contains_key("material") {
        base_req.insert("color".into(), json!(SPACE_COLOR));
    }
    let a = area(&outer);
    let ex = json!({"profile": {"type": "polygon", "points": outer}, "depth": h, "position": {"origin": [0.0, 0.0, z0]}});
    let (m2, m3) = (s.m2, s.m3);
    let q = json!({"Qto_SpaceBaseQuantities": {
        "Height": h, "GrossPerimeter": round6(perimeter(&outer)),
        "GrossFloorArea": area_quantity(a * m2), "NetFloorArea": area_quantity(a * m2),
        "GrossVolume": volume_quantity(a * h * m3), "NetVolume": volume_quantity(a * h * m3),
    }});
    Ok(element_request(base_req, req, vec![ex], json!({}), q))
}

fn column(req: &Json, elev: f64, s: Scale) -> Result<Json> {
    let p = get_point::<2>(req, "at", "column")?;
    let h = positive(req, "height", "column")?;
    let z0 = elev + optional_number(req, "base")?.unwrap_or(0.0);
    let rot = optional_number(req, "rotation")?.unwrap_or(0.0).to_radians();
    let x_axis = [rot.cos(), rot.sin(), 0.0];
    let (profile, section) = if let Some(dm) = optional_number(req, "diameter")? {
        if dm <= 0.0 {
            return err("column: \"diameter\" must be positive");
        }
        (json!({"type": "circle", "radius": dm / 2.0}), std::f64::consts::PI * dm * dm / 4.0)
    } else {
        let w = positive(req, "width", "column")?;
        let d = optional_number(req, "depth")?.unwrap_or(w);
        if d <= 0.0 {
            return err("column: \"depth\" must be positive");
        }
        (json!({"type": "rectangle", "x": w, "y": d}), w * d)
    };
    let ex = json!({"profile": profile, "depth": h, "position": {"origin": [p[0], p[1], z0], "x_axis": x_axis, "z_axis": [0.0, 0.0, 1.0]}});
    let (m2, m3) = (s.m2, s.m3);
    let base_req = base_request(req, "IfcColumn");
    let q = base_quantities(class_of(&base_req), json!({
        "Length": h, "CrossSectionArea": area_quantity(section * m2), "GrossVolume": volume_quantity(section * h * m3), "NetVolume": volume_quantity(section * h * m3),
    }));
    Ok(element_request(base_req, req, vec![ex], json!({}), q))
}

fn beam(req: &Json, elev: f64, s: Scale) -> Result<Json> {
    let a = get_point::<3>(req, "start", "beam")?;
    let b = get_point::<3>(req, "end", "beam")?;
    let w = positive(req, "width", "beam")?;
    let h = positive(req, "height", "beam")?;
    let dv = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let len = dot(dv, dv).sqrt();
    let z = norm(dv).ok_or_else(|| Error::refused("beam: start and end are the same point"))?;
    // profile X: horizontal, across the beam; profile Y = Z x X (up for a level beam)
    let across = [-z[1], z[0], 0.0];
    let x = if dot(across, across).sqrt() > EPS { norm(across).unwrap_or([1.0, 0.0, 0.0]) } else { [1.0, 0.0, 0.0] };
    let y = cross(z, x);
    let shift = match req.get("justify").and_then(Json::as_str).unwrap_or("center") {
        "center" => 0.0,
        "top" => -h / 2.0,
        "bottom" => h / 2.0,
        j => return err(format!("beam: justify must be center, top or bottom, not {j:?}")),
    };
    let o = [a[0] + y[0] * shift, a[1] + y[1] * shift, elev + a[2] + y[2] * shift];
    let ex = json!({"profile": {"type": "rectangle", "x": w, "y": h}, "depth": len,
                    "position": {"origin": o, "x_axis": x, "z_axis": z}});
    let (m2, m3) = (s.m2, s.m3);
    let base_req = base_request(req, "IfcBeam");
    let q = base_quantities(class_of(&base_req), json!({
        "Length": round6(len), "CrossSectionArea": area_quantity(w * h * m2), "GrossVolume": volume_quantity(w * h * len * m3), "NetVolume": volume_quantity(w * h * len * m3),
    }));
    Ok(element_request(base_req, req, vec![ex], json!({}), q))
}

/// The `box` op (an axis-aligned box between `min` and `max`).
fn cuboid(req: &Json, elev: f64) -> Result<Json> {
    let lo = get_point::<3>(req, "min", "box")?;
    let hi = get_point::<3>(req, "max", "box")?;
    let (x0, x1) = (lo[0].min(hi[0]), lo[0].max(hi[0]));
    let (y0, y1) = (lo[1].min(hi[1]), lo[1].max(hi[1]));
    let (z0, z1) = (lo[2].min(hi[2]), lo[2].max(hi[2]));
    if x1 - x0 <= 0.0 || y1 - y0 <= 0.0 || z1 - z0 <= 0.0 {
        return err("box: min and max must differ in x, y and z");
    }
    let ex = rect_extrusion(x1 - x0, y1 - y0, [(x0 + x1) / 2.0, (y0 + y1) / 2.0, elev + z0], [1.0, 0.0, 0.0], z1 - z0);
    Ok(element_request(base_request(req, "IfcBuildingElementProxy"), req, vec![ex], json!({}), json!({})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openings_where_the_wall_was_cut_off() {
        let wall = |start: f64, end: f64, offset: f64| json!({"start": [0, 0], "end": [4, 0], "thickness": 0.2, "height": 3, "extend_start": start, "extend_end": end, "openings": [{"offset": offset, "width": 1, "height": 2}]});
        for (start, end, offset) in [(-1.5, 0.0, 0.0), (0.0, -1.0, 3.0)] {
            let e = expand("wall", &wall(start, end, offset), 0.0, 1.0).unwrap_err().message;
            assert!(e.contains("there is no wall at offset"), "{e}");
        }
        for (start, end, offset, said) in [(-0.1, 0.0, 0.0, 1), (0.0, -0.1, 3.0, 1), (0.1, 0.1, 0.0, 0), (-0.1, -0.1, 1.0, 0)] {
            let req = wall(start, end, offset);
            expand("wall", &req, 0.0, 1.0).unwrap();
            assert_eq!(doubtful("wall", &req).len(), said, "{req}");
        }
    }

    #[test]
    fn outlines_that_make_no_shape_are_refused() {
        let slab = |outline: Json, holes: Json| expand("slab", &json!({"outline": outline, "thickness": 0.2, "holes": holes}), 0.0, 1.0).map_err(|e| e.message);
        let refused = |outline: Json, holes: Json, why: &str| {
            let e = slab(outline.clone(), holes).unwrap_err();
            assert!(e.contains(why), "{outline}: {e}");
        };
        let none = || json!([]);
        // a bow tie, also with the crossing as a corner, one of unequal halves, and a star
        refused(json!([[0, 0], [4, 4], [4, 0], [0, 4]]), none(), "slab.outline crosses itself");
        refused(json!([[0, 0], [2, 2], [4, 4], [4, 0], [2, 2], [0, 4]]), none(), "crosses itself");
        refused(json!([[0, 0], [6, 6], [6, 0], [0, 2]]), none(), "crosses itself");
        refused(json!([[0, 3], [2, -3], [-3, 1], [3, 1], [-2, -3]]), none(), "crosses itself");
        refused(json!([[0, 0], [1, 1], [2, 2]]), none(), "has no area");
        refused(json!([[1000000, 1000000], [1000000.1, 1000000.1], [1000000.3, 1000000.3]]), none(), "has no area");
        let square = || json!([[0, 0], [4, 0], [4, 4], [0, 4]]);
        refused(square(), json!([[[1, 1], [2, 2], [2, 1], [1, 2]]]), "slab.holes[0] crosses itself");
        refused(square(), json!([[[-1, -1], [5, -1], [5, 5], [-1, 5]]]), "leave nothing");
        assert!(expand("space", &json!({"outline": [[0, 0], [4, 4], [4, 0], [0, 4]], "height": 3}), 0.0, 1.0).unwrap_err().message.contains("space.outline crosses itself"));
        // fine: either way round, corners that go in, a hole joined to the edge by a cut, small and far away
        for outline in [
            json!([[0, 4], [4, 4], [4, 0], [0, 0]]),
            json!([[0, 0], [4, 0], [4, 4], [2, 1], [0, 4]]),
            json!([[0, 0], [4, 0], [4, 4], [0, 4], [0, 0.0], [1, 1], [1, 3], [3, 3], [3, 1], [1, 1]]),
            json!([[500000.0, 4000000.0], [500000.01, 4000000.0], [500000.01, 4000000.01], [500000.0, 4000000.01]]),
        ] {
            slab(outline.clone(), none()).unwrap_or_else(|e| panic!("{outline}: {e}"));
        }
        // outside: said, since it does no harm
        let outside = json!({"outline": square(), "thickness": 0.2, "holes": [[[1, 1], [2, 1], [2, 2]], [[6, 6], [7, 6], [7, 7]]]});
        expand("slab", &outside, 0.0, 1.0).unwrap();
        assert_eq!(doubtful("slab", &outside), ["slab.holes[1] is outside the slab and cuts nothing"]);
    }

    #[test]
    fn wall_quantities_and_openings() {
        let r = expand(
            "wall",
            &json!({"start":[0,0],"end":[4000,0],"thickness":200,"height":3000,"external":true,"storey":"L1",
                    "openings":[{"offset":500,"width":900,"height":2100},{"offset":2000,"width":1200,"height":1200,"sill":900,"name":"W1"}],
                    "psets":{"Pset_WallCommon":{"FireRating":"EI60"}}}),
            1000.0,
            0.001,
        )
        .unwrap();
        assert_eq!(r["class"], "IfcWall");
        assert_eq!(r["predefined_type"], "SOLIDWALL");
        assert_eq!(r["psets"]["Pset_WallCommon"]["IsExternal"], true);
        assert_eq!(r["psets"]["Pset_WallCommon"]["FireRating"], "EI60");
        let q = &r["quantities"]["Qto_WallBaseQuantities"];
        assert_eq!(q["Length"], 4000.0);
        assert_eq!(q["GrossSideArea"]["value"], 12.0);
        assert!((q["NetSideArea"]["value"].as_f64().unwrap() - (12.0 - 0.9 * 2.1 - 1.2 * 1.2)).abs() < 1e-9);
        // body at the storey elevation, centred on the axis
        assert_eq!(r["extrusions"][0]["position"]["origin"], json!([2000.0, 0.0, 1000.0]));
        let o = r["openings"].as_array().unwrap();
        assert_eq!(o.len(), 2);
        assert_eq!(o[0]["fill"]["class"], "IfcDoor");
        assert_eq!(o[0]["fill"]["storey"], "L1");
        assert_eq!(o[1]["fill"]["class"], "IfcWindow");
        assert_eq!(o[1]["fill"]["name"], "W1");
        assert_eq!(o[1]["extrusions"][0]["position"]["origin"], json!([2600.0, 0.0, 1900.0]));
        assert!(r.get("openings").is_some() && r.get("start").is_none());
    }

    #[test]
    fn bad_input_is_explained() {
        let e = expand("wall", &json!({"start":[0,0],"end":[1,0],"thickness":0.2,"height":3,"openings":[{"offset":0.5,"width":1,"height":2}]}), 0.0, 1.0).unwrap_err();
        assert!(e.message.contains("outside the wall"), "{}", e.message);
        assert!(expand("slab", &json!({"thickness":0.2}), 0.0, 1.0).unwrap_err().message.contains("outline"));
        assert!(expand("wall", &json!({"start":[0,0],"end":[0,0],"thickness":0.2,"height":3}), 0.0, 1.0).is_err());
    }

    #[test]
    fn small_parts_keep_their_quantities() {
        for (x, rounded) in [(12.3456789, 12.345679), (0.1 + 0.2, 0.3), (2.827433388e-6, 2.82743e-6), (9e-7, 9e-7), (3.848451e-8, 3.84845e-8), (0.0, 0.0), (-0.5, -0.5), (1e-7, 1e-7), (48.0, 48.0)] {
            assert_eq!(round6(x), rounded, "{x}");
        }
        // 3 x 3 x 100 mm
        let beam = expand("beam", &json!({"start": [0, 0, 0], "end": [100, 0, 0], "width": 3, "height": 3}), 0.0, 0.001).unwrap();
        let q = &beam["quantities"]["Qto_BeamBaseQuantities"];
        assert_eq!((&q["NetVolume"]["value"], &q["CrossSectionArea"]["value"]), (&json!(9e-7), &json!(9e-6)));
        // a wire of 0.7 mm
        let wire = expand("column", &json!({"at": [0, 0], "height": 100, "diameter": 0.7}), 0.0, 0.001).unwrap();
        assert_eq!(wire["quantities"]["Qto_ColumnBaseQuantities"]["GrossVolume"]["value"], 3.84845e-8);
    }

    #[test]
    fn shared_and_outside_parts_of_holes_count_once_or_not_at_all() {
        let square = |x: f64, y: f64, a: f64| vec![[x, y], [x + a, y], [x + a, y + a], [x, y + a]];
        let left = |holes: &[Vec<[f64; 2]>]| area_left(&square(0.0, 0.0, 4.0), holes);
        for (holes, area) in [
            (vec![], 16.0),
            (vec![square(1.0, 1.0, 1.0)], 15.0),
            // apart, touching, overlapping (with a crossing at no corner), the same, one in the other
            (vec![square(0.5, 0.5, 1.0), square(2.0, 2.0, 1.0)], 14.0),
            (vec![square(1.0, 1.0, 1.0), square(2.0, 1.0, 1.0)], 14.0),
            (vec![square(1.0, 1.0, 1.0), square(1.5, 1.5, 1.0)], 14.25),
            (vec![square(1.0, 1.0, 1.0), square(1.0, 1.0, 1.0)], 15.0),
            (vec![square(1.0, 1.0, 2.0), square(1.5, 1.5, 1.0)], 12.0),
            // over the edge, outside, everything
            (vec![square(3.0, 3.0, 2.0)], 15.0),
            (vec![square(5.0, 5.0, 2.0)], 16.0),
            (vec![square(-1.0, -1.0, 6.0)], 0.0),
            // a diamond across a square, turned the other way round
            (vec![square(1.0, 1.0, 2.0), vec![[2.0, 0.5], [0.5, 2.0], [2.0, 3.5], [3.5, 2.0]]], 16.0 - 5.0),
        ] {
            assert!((left(&holes) - area).abs() < 1e-12, "{holes:?}: {} for {area}", left(&holes));
        }
    }

    #[test]
    fn a_class_gets_the_quantities_the_standard_has_for_it() {
        let sets = |op: &str, class: &str| {
            let mut req = json!({"class": class, "rect": [0, 0, 2, 1], "thickness": 0.1, "at": [0, 0], "start": [0, 0], "end": [1, 0], "width": 1, "height": 1});
            if op == "beam" {
                (req["start"], req["end"]) = (json!([0, 0, 0]), json!([1, 0, 0]));
            }
            let q = expand(op, &req, 0.0, 1.0).unwrap()["quantities"].clone();
            let names = |v: &Json| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>().join(" ");
            q.as_object().unwrap().iter().map(|(set, v)| format!("{set}: {}", names(v))).collect::<Vec<_>>()
        };
        assert_eq!(sets("slab", "IfcRoof"), ["BaseQuantities: GrossVolume NetVolume Perimeter Width", "Qto_RoofBaseQuantities: GrossArea NetArea"]);
        assert_eq!(sets("slab", "IfcFooting"), ["BaseQuantities: GrossArea NetArea Perimeter", "Qto_FootingBaseQuantities: GrossVolume Height NetVolume"]);
        assert_eq!(sets("slab", "IfcSlabStandardCase"), ["Qto_SlabBaseQuantities: GrossArea GrossVolume NetArea NetVolume Perimeter Width"]);
        assert_eq!(sets("slab", "IfcGeographicElement"), ["BaseQuantities: GrossArea GrossVolume NetArea NetVolume Perimeter Width"]);
        assert_eq!(sets("beam", "IfcMember"), ["Qto_MemberBaseQuantities: CrossSectionArea GrossVolume Length NetVolume"]);
        assert_eq!(sets("column", "IfcPile"), ["Qto_PileBaseQuantities: CrossSectionArea GrossVolume Length NetVolume"]);
        assert!(sets("wall", "IfcWallStandardCase")[0].starts_with("Qto_WallBaseQuantities"));
    }

    #[test]
    fn slab_space_column_beam_box() {
        let s = expand("slab", &json!({"rect":[0,0,8,6],"thickness":0.2,"holes":[[[1,1],[2,1],[2,2],[1,2]]]}), 3.0, 1.0).unwrap();
        let q = &s["quantities"]["Qto_SlabBaseQuantities"];
        assert_eq!(q["GrossArea"]["value"], 48.0);
        assert_eq!(q["NetArea"]["value"], 47.0);
        assert_eq!(q["Perimeter"], 28.0);
        assert_eq!(s["extrusions"][0]["position"]["origin"], json!([0.0, 0.0, 2.8]));
        assert_eq!(s["predefined_type"], "FLOOR");
        let r = expand("slab", &json!({"class":"IfcRoof","rect":[0,0,1,1],"thickness":0.1}), 0.0, 1.0).unwrap();
        assert!(r["quantities"].get("Qto_RoofBaseQuantities").is_some());
        assert!(r.get("predefined_type").is_none());
        let sp = expand("space", &json!({"outline":[[0,0],[4000,0],[4000,3000],[0,3000],[0,0]],"height":2800,"long_name":"Living"}), 0.0, 0.001).unwrap();
        assert_eq!(sp["class"], "IfcSpace");
        assert_eq!(sp["quantities"]["Qto_SpaceBaseQuantities"]["NetFloorArea"]["value"], 12.0);
        let c = expand("column", &json!({"at":[1,1],"diameter":0.4,"height":3}), 0.0, 1.0).unwrap();
        assert_eq!(c["class"], "IfcColumn");
        assert!((c["quantities"]["Qto_ColumnBaseQuantities"]["NetVolume"]["value"].as_f64().unwrap() - 0.376991).abs() < 1e-6);
        let b = expand("beam", &json!({"start":[0,0,3],"end":[5,0,3],"width":0.3,"height":0.5,"justify":"top"}), 0.0, 1.0).unwrap();
        assert_eq!(b["extrusions"][0]["position"]["origin"], json!([0.0, 0.0, 2.75]));
        assert_eq!(b["quantities"]["Qto_BeamBaseQuantities"]["Length"], 5.0);
        let x = expand("box", &json!({"class":"IfcFurniture","name":"Bed","min":[0,0,0],"max":[1.6,2,0.45]}), 3.0, 1.0).unwrap();
        assert_eq!(x["class"], "IfcFurniture");
        assert_eq!(x["extrusions"][0]["position"]["origin"], json!([0.8, 1.0, 3.0]));
    }
}
