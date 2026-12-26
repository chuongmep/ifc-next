//! `materials`: what the elements are made of, and how much of each material there is.

use super::query::{element_query, file_warnings};
use crate::{ErrorCode, OpError, OpResult};
use ifcnext::query::materials::{takeoff, Material, VolumeSource};
use ifcnext::Model;
use serde_json::{json, Value as Json};
use std::collections::BTreeMap;

/// The total of one material name.
#[derive(Default)]
struct Total {
    category: Option<String>,
    density: Option<f64>,
    elements: u64,
    volume: f64,
    weight: f64,
    /// Elements that have the material, but do not say how much of it.
    unknown: u64,
}

/// An option that is on unless it is `false`.
fn flag(req: &Json, name: &str) -> OpResult<bool> {
    match &req[name] {
        Json::Null => Ok(true),
        Json::Bool(b) => Ok(*b),
        _ => Err(OpError::new(ErrorCode::BadRequest, format!("{name} must be true or false"))),
    }
}

/// `{"types"?,"where"?,"shapes"?:true,"list"?:true}` → `{"units","materials":[{"material","category","density","elements","volume",
/// "weight","unknown"}],"elements":[{"id","guid","type","name","storey","type_name","volume","source","parts":[..]}],"warnings"?}`.
/// Volumes are in m³, thicknesses in metres, whatever the units of the project.
pub fn materials(m: &Model, req: &Json) -> OpResult<Json> {
    let found = takeoff(m, &element_query(req)?, flag(req, "shapes")?)?;
    let mut totals: BTreeMap<Option<&str>, Total> = BTreeMap::new();
    let mut elements = Vec::new();
    let none = Material::default();
    for e in &found.elements {
        let mut parts = Vec::new();
        // material name → its volume in this element, `None` when a part of it has none
        let mut here: BTreeMap<Option<&str>, (Option<f64>, f64, &Material)> = BTreeMap::new();
        for p in &e.parts {
            let material = p.material.and_then(|id| found.materials.get(&id)).unwrap_or(&none);
            let volume = e.volume.zip(p.share).map(|(v, s)| v * s);
            parts.push(json!({"material": material.name, "category": material.category, "kind": p.kind.as_str(), "name": p.name, "thickness": p.thickness, "share": p.share, "volume": volume}));
            let h = here.entry(material.name.as_deref()).or_insert((Some(0.0), 0.0, material));
            h.0 = h.0.zip(volume).map(|(a, b)| a + b);
            h.1 += volume.zip(material.density).map_or(0.0, |(v, d)| v * d);
        }
        if e.parts.is_empty() {
            here.insert(None, (e.volume, 0.0, &none));
        }
        if !e.counted_in_parts {
            for (name, (volume, weight, material)) in here {
                let t = totals.entry(name).or_default();
                t.category = t.category.take().or_else(|| material.category.clone());
                t.density = t.density.or(material.density);
                t.elements += 1;
                t.volume += volume.unwrap_or(0.0);
                t.weight += weight;
                t.unknown += u64::from(volume.is_none());
            }
        }
        let field = |name: &str| e.record.get(name).and_then(|v| serde_json::from_str::<Json>(&v.to_json()).ok()).unwrap_or(Json::Null);
        let source = e.source.map(|s| match s {
            VolumeSource::Stated => "stated",
            VolumeSource::Shape => "shape",
        });
        let mut row = json!({"id": e.record.id, "guid": field("guid"), "type": field("type"), "name": field("name"), "storey": field("storey"), "type_name": field("type_name"), "volume": e.volume, "source": source, "parts": parts});
        if e.counted_in_parts {
            row["counted_in_parts"] = json!(true);
        }
        elements.push(row);
    }
    let mut rows: Vec<_> = totals.into_iter().collect();
    rows.sort_by(|a, b| b.1.volume.total_cmp(&a.1.volume));
    let rows: Vec<Json> = rows
        .into_iter()
        .map(|(name, t)| json!({"material": name, "category": t.category, "density": t.density, "elements": t.elements, "volume": t.volume, "weight": t.density.map(|_| t.weight), "unknown": t.unknown}))
        .collect();
    let mut out = json!({"units": {"thickness": "m", "volume": "m³", "density": "kg/m³", "weight": "kg"}, "materials": rows});
    if flag(req, "list")? {
        out["elements"] = Json::Array(elements);
    }
    let warnings = file_warnings(m);
    if !warnings.is_empty() {
        out["warnings"] = json!(warnings);
    }
    Ok(out)
}
