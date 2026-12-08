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
    Err(Error(m.into()))
}

fn num(v: &Json, k: &str) -> Result<Option<f64>> {
    match v.get(k) {
        None | Some(Json::Null) => Ok(None),
        Some(x) => match x.as_f64() {
            Some(f) if f.is_finite() => Ok(Some(f)),
            _ => err(format!("{k:?} must be a number")),
        },
    }
}
fn need(v: &Json, k: &str, op: &str) -> Result<f64> {
    num(v, k)?.ok_or_else(|| Error(format!("{op} needs {k:?}")))
}
fn positive(v: &Json, k: &str, op: &str) -> Result<f64> {
    let x = need(v, k, op)?;
    if x > 0.0 {
        Ok(x)
    } else {
        err(format!("{op}: {k:?} must be positive"))
    }
}
fn point<const N: usize>(v: &Json, what: &str) -> Result<[f64; N]> {
    let a = v.as_array().filter(|a| a.len() == N).ok_or_else(|| Error(format!("{what} must be an array of {N} numbers")))?;
    let mut o = [0.0; N];
    for (i, x) in a.iter().enumerate() {
        o[i] = x.as_f64().filter(|f| f.is_finite()).ok_or_else(|| Error(format!("{what} must contain numbers")))?;
    }
    Ok(o)
}
fn get_point<const N: usize>(v: &Json, k: &str, op: &str) -> Result<[f64; N]> {
    point(v.get(k).ok_or_else(|| Error(format!("{op} needs {k:?}")))?, &format!("{op}.{k}"))
}
fn polygon(v: &Json, what: &str) -> Result<Vec<[f64; 2]>> {
    let a = v.as_array().ok_or_else(|| Error(format!("{what} must be an array of [x,y] points")))?;
    let mut pts: Vec<[f64; 2]> = a.iter().map(|p| point::<2>(p, what)).collect::<Result<_>>()?;
    if pts.len() > 1 && pts[0] == pts[pts.len() - 1] {
        pts.pop();
    }
    if pts.len() < 3 {
        return err(format!("{what} needs at least 3 points"));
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
    let n = p.len();
    (0..n).map(|i| p[i][0] * p[(i + 1) % n][1] - p[(i + 1) % n][0] * p[i][1]).sum::<f64>().abs() / 2.0
}
fn perimeter(p: &[[f64; 2]]) -> f64 {
    let n = p.len();
    (0..n).map(|i| ((p[(i + 1) % n][0] - p[i][0]).powi(2) + (p[(i + 1) % n][1] - p[i][1]).powi(2)).sqrt()).sum()
}
fn r6(x: f64) -> f64 {
    (x * 1e6).round() / 1e6
}
fn qa(x: f64) -> Json {
    json!({"type": "area", "value": r6(x)})
}
fn qv(x: f64) -> Json {
    json!({"type": "volume", "value": r6(x)})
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

fn finish(mut m: Map<String, Json>, req: &Json, extrusions: Vec<Json>, psets: Json, quantities: Json) -> Json {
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

/// Expand a high-level op into an `element` request. `elev` is the storey
/// elevation, `m` the length unit in metres.
pub fn expand(op: &str, req: &Json, elev: f64, m: f64) -> Result<Json> {
    let (m2, m3) = (m * m, m * m * m);
    match op {
        "wall" => {
            let a = get_point::<2>(req, "start", op)?;
            let b = get_point::<2>(req, "end", op)?;
            let t = num(req, "thickness")?.or(num(req, "width")?).ok_or_else(|| Error("wall needs \"thickness\"".into()))?;
            if t <= 0.0 {
                return err("wall: \"thickness\" must be positive");
            }
            let h = positive(req, "height", op)?;
            let base = num(req, "base")?.unwrap_or(0.0);
            let (es, ee) = (num(req, "extend_start")?.unwrap_or(0.0), num(req, "extend_end")?.unwrap_or(0.0));
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let len = (dx * dx + dy * dy).sqrt();
            if len <= 0.0 {
                return err("wall: start and end are the same point");
            }
            let d = [dx / len, dy / len, 0.0];
            let z0 = elev + base;
            let at = |u: f64, z: f64| [a[0] + d[0] * u, a[1] + d[1] * u, z];
            let body_len = len + es + ee;
            if body_len <= 0.0 {
                return err("wall: extend_start/extend_end leave no wall");
            }
            let body = rect_extrusion(body_len, t, at((len + ee - es) / 2.0, z0), d, h);
            let mut base_req = base_request(req, "IfcWall");
            if !base_req.contains_key("predefined_type") && base_req.get("class").and_then(Json::as_str).is_some_and(|c| c.eq_ignore_ascii_case("IfcWall")) {
                base_req.insert("predefined_type".into(), json!(if req.get("external").and_then(Json::as_bool) == Some(true) { "SOLIDWALL" } else { "STANDARD" }));
            }
            // openings
            let mut openings = vec![];
            let mut cut = 0.0;
            for (i, o) in req.get("openings").and_then(Json::as_array).map(|a| a.as_slice()).unwrap_or(&[]).iter().enumerate() {
                let what = format!("wall.openings[{i}]");
                let off = num(o, "offset")?.ok_or_else(|| Error(format!("{what} needs \"offset\" (from the wall start)")))?;
                let w = num(o, "width")?.filter(|x| *x > 0.0).ok_or_else(|| Error(format!("{what} needs a positive \"width\"")))?;
                let oh = num(o, "height")?.filter(|x| *x > 0.0).ok_or_else(|| Error(format!("{what} needs a positive \"height\"")))?;
                let sill = num(o, "sill")?.unwrap_or(0.0);
                if off < 0.0 || off + w > len + 1e-9 {
                    return err(format!("{what}: offset {off} + width {w} is outside the wall (length {})", r6(len)));
                }
                if sill < 0.0 || sill + oh > h + 1e-9 {
                    return err(format!("{what}: sill {sill} + height {oh} is outside the wall (height {h})"));
                }
                cut += w * oh;
                let kind = o.get("kind").and_then(Json::as_str).unwrap_or(if sill == 0.0 { "door" } else { "window" });
                let c = at(off + w / 2.0, z0 + sill);
                let mut op_req = json!({"extrusions": [rect_extrusion(w, t * 1.2, c, d, oh)]});
                if let Some(n) = o.get("name").and_then(Json::as_str) {
                    op_req["name"] = json!(format!("{n} opening"));
                }
                let fill_spec = o.get("fill");
                let fill = match (kind, fill_spec) {
                    (_, Some(Json::Bool(false))) | ("opening", None) | ("opening", Some(Json::Null)) => None,
                    ("door" | "window", _) | ("opening", Some(Json::Object(_))) => {
                        let door = kind == "door";
                        let panel = num(o, "panel")?.unwrap_or(t * if door { 0.25 } else { 0.15 });
                        let class = if door { "IfcDoor" } else { "IfcWindow" };
                        let mut f = json!({
                            "class": class,
                            "name": o.get("name").cloned().unwrap_or(json!(if door { "Door" } else { "Window" })),
                            "predefined_type": if door { "DOOR" } else { "WINDOW" },
                            "overall_width": w, "overall_height": oh,
                            "extrusions": [rect_extrusion(w, panel, c, d, oh)],
                            "quantities": {format!("Qto_{}BaseQuantities", &class[3..]): {"Width": w, "Height": oh, "Area": qa(w * oh * m2)}},
                        });
                        if let Some(st) = base_req.get("storey") {
                            f["storey"] = st.clone();
                        }
                        for k in ["material", "color", "type", "tag"] {
                            if let Some(v) = o.get(k) {
                                f[k] = v.clone();
                            }
                        }
                        if f.get("material").is_none() && f.get("color").is_none() {
                            f["color"] = json!(if door { "#8B5A2B" } else { "#9CC9E888" });
                        }
                        if let Some(Json::Object(over)) = fill_spec {
                            for (k, v) in over {
                                f[k.as_str()] = v.clone();
                            }
                        }
                        Some(f)
                    }
                    (k, _) => return err(format!("{what}: kind must be door, window or opening, not {k:?}")),
                };
                if let Some(f) = fill {
                    op_req["fill"] = f;
                }
                openings.push(op_req);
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
            let gross = len * h;
            let net = gross - cut;
            let q = json!({"Qto_WallBaseQuantities": {
                "Length": r6(len), "Width": t, "Height": h,
                "GrossSideArea": qa(gross * m2), "NetSideArea": qa(net * m2),
                "GrossVolume": qv(gross * t * m3), "NetVolume": qv(net * t * m3),
            }});
            Ok(finish(base_req, req, vec![body], psets, q))
        }
        "slab" => {
            let outer = footprint(req, op)?;
            let t = positive(req, "thickness", op)?;
            let top = elev + num(req, "elevation")?.unwrap_or(0.0);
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
            let net = gross - holes.iter().map(|h| area(h)).sum::<f64>();
            let ex = json!({"profile": {"type": "polygon", "points": outer, "holes": holes}, "depth": t,
                            "position": {"origin": [0.0, 0.0, top - t]}});
            let qname = format!("Qto_{}BaseQuantities", class.strip_prefix("Ifc").or_else(|| class.strip_prefix("IFC")).unwrap_or(&class));
            let q = json!({qname: {
                "Width": t, "Perimeter": r6(perimeter(&outer)),
                "GrossArea": qa(gross * m2), "NetArea": qa(net * m2),
                "GrossVolume": qv(gross * t * m3), "NetVolume": qv(net * t * m3),
            }});
            Ok(finish(base_req, req, vec![ex], json!({}), q))
        }
        "space" => {
            let outer = footprint(req, op)?;
            let h = positive(req, "height", op)?;
            let z0 = elev + num(req, "base")?.unwrap_or(0.0);
            let mut base_req = base_request(req, "IfcSpace");
            base_req.insert("class".into(), json!("IfcSpace"));
            if !base_req.contains_key("color") && !base_req.contains_key("material") {
                base_req.insert("color".into(), json!("#7FD3FF33"));
            }
            let a = area(&outer);
            let ex = json!({"profile": {"type": "polygon", "points": outer}, "depth": h, "position": {"origin": [0.0, 0.0, z0]}});
            let q = json!({"Qto_SpaceBaseQuantities": {
                "Height": h, "GrossPerimeter": r6(perimeter(&outer)),
                "GrossFloorArea": qa(a * m2), "NetFloorArea": qa(a * m2),
                "GrossVolume": qv(a * h * m3), "NetVolume": qv(a * h * m3),
            }});
            Ok(finish(base_req, req, vec![ex], json!({}), q))
        }
        "column" => {
            let p = get_point::<2>(req, "at", op)?;
            let h = positive(req, "height", op)?;
            let z0 = elev + num(req, "base")?.unwrap_or(0.0);
            let rot = num(req, "rotation")?.unwrap_or(0.0).to_radians();
            let x_axis = [rot.cos(), rot.sin(), 0.0];
            let (profile, section) = if let Some(dm) = num(req, "diameter")? {
                if dm <= 0.0 {
                    return err("column: \"diameter\" must be positive");
                }
                (json!({"type": "circle", "radius": dm / 2.0}), std::f64::consts::PI * dm * dm / 4.0)
            } else {
                let w = positive(req, "width", op)?;
                let d = num(req, "depth")?.unwrap_or(w);
                if d <= 0.0 {
                    return err("column: \"depth\" must be positive");
                }
                (json!({"type": "rectangle", "x": w, "y": d}), w * d)
            };
            let ex = json!({"profile": profile, "depth": h, "position": {"origin": [p[0], p[1], z0], "x_axis": x_axis, "z_axis": [0.0, 0.0, 1.0]}});
            let q = json!({"Qto_ColumnBaseQuantities": {
                "Length": h, "CrossSectionArea": qa(section * m2), "GrossVolume": qv(section * h * m3), "NetVolume": qv(section * h * m3),
            }});
            Ok(finish(base_request(req, "IfcColumn"), req, vec![ex], json!({}), q))
        }
        "beam" => {
            let a = get_point::<3>(req, "start", op)?;
            let b = get_point::<3>(req, "end", op)?;
            let w = positive(req, "width", op)?;
            let h = positive(req, "height", op)?;
            let dv = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let len = (dv[0] * dv[0] + dv[1] * dv[1] + dv[2] * dv[2]).sqrt();
            if len <= 0.0 {
                return err("beam: start and end are the same point");
            }
            let z = [dv[0] / len, dv[1] / len, dv[2] / len];
            // profile X: horizontal, across the beam; profile Y = Z x X (up for a level beam)
            let hx = [-z[1], z[0], 0.0];
            let hl = (hx[0] * hx[0] + hx[1] * hx[1]).sqrt();
            let x = if hl > 1e-9 { [hx[0] / hl, hx[1] / hl, 0.0] } else { [1.0, 0.0, 0.0] };
            let y = [z[1] * x[2] - z[2] * x[1], z[2] * x[0] - z[0] * x[2], z[0] * x[1] - z[1] * x[0]];
            let shift = match req.get("justify").and_then(Json::as_str).unwrap_or("center") {
                "center" => 0.0,
                "top" => -h / 2.0,
                "bottom" => h / 2.0,
                j => return err(format!("beam: justify must be center, top or bottom, not {j:?}")),
            };
            let o = [a[0] + y[0] * shift, a[1] + y[1] * shift, elev + a[2] + y[2] * shift];
            let ex = json!({"profile": {"type": "rectangle", "x": w, "y": h}, "depth": len,
                            "position": {"origin": o, "x_axis": x, "z_axis": z}});
            let q = json!({"Qto_BeamBaseQuantities": {
                "Length": r6(len), "CrossSectionArea": qa(w * h * m2), "GrossVolume": qv(w * h * len * m3), "NetVolume": qv(w * h * len * m3),
            }});
            Ok(finish(base_request(req, "IfcBeam"), req, vec![ex], json!({}), q))
        }
        "box" => {
            let lo = get_point::<3>(req, "min", op)?;
            let hi = get_point::<3>(req, "max", op)?;
            let (x0, x1) = (lo[0].min(hi[0]), lo[0].max(hi[0]));
            let (y0, y1) = (lo[1].min(hi[1]), lo[1].max(hi[1]));
            let (z0, z1) = (lo[2].min(hi[2]), lo[2].max(hi[2]));
            if x1 - x0 <= 0.0 || y1 - y0 <= 0.0 || z1 - z0 <= 0.0 {
                return err("box: min and max must differ in x, y and z");
            }
            let ex = rect_extrusion(x1 - x0, y1 - y0, [(x0 + x1) / 2.0, (y0 + y1) / 2.0, elev + z0], [1.0, 0.0, 0.0], z1 - z0);
            Ok(finish(base_request(req, "IfcBuildingElementProxy"), req, vec![ex], json!({}), json!({})))
        }
        _ => err(format!("unknown building operation {op:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(e.0.contains("outside the wall"), "{}", e.0);
        assert!(expand("slab", &json!({"thickness":0.2}), 0.0, 1.0).unwrap_err().0.contains("outline"));
        assert!(expand("wall", &json!({"start":[0,0],"end":[0,0],"thickness":0.2,"height":3}), 0.0, 1.0).is_err());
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
