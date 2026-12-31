//! JSON operations on an [`Editor`]: the `editor.open` object of the C ABI,
//! the static `edit` operation, `ifcnext edit` and the MCP tool `ifc_edit`
//! all run [`Editor::call`] (see docs/ABI.md, "Editor").
//!
//! | op | request | reply |
//! |---|---|---|
//! | `set_attribute` | `id` (or `element`), `attribute` (name or index), `value`; or `attributes` {name: value} | `{"id","set":{name: index}}` |
//! | `set_property` | `element`, `pset`, `name` + `value`, or `properties` {name: value} | `{"element","pset","created"}` |
//! | `set_quantity` | `element`, `qto`, `name` + `value` (+ `kind`?), or `quantities` {name: value or {type,value}} | `{"element","qto","created"}` |
//! | `set_material` | `element` or `elements`, `material` (name, or id of a material, layer set, ...; null takes it off) | `{"elements":[ids],"material","created"}` |
//! | `delete_element` | `id` / `ids` / `element` (ids or GlobalIds) | `{"deleted":[ids],"relationships","property_sets","updated"}` |
//! | `set_map_position` | `crs`, `east`, `north`, `height`?, `rotation`? (metres, degrees) | `{"ids","crs"}` |
//! | `remove_unused` | | `{"removed","types":{type: count}}` |
//! | `get` | `ids` | `[{"id","type","args"} or null]` |
//! | `status` | | `{"path","schema","entities","changed","added","deleted","next_id"}` |
//! | `save` | `path`? (default: in place, atomically), `overwrite`? | `{"path","bytes","entities","changed","added","deleted"}` |
//! | writer ops | `storey`, `material`, `type`, `mesh`, `extrusion`, `element`, `opening`, `pset`, `wall`, `slab`, `space`, `column`, `beam`, `box` | as for writers |

use crate::map::Place;
use crate::overlay::Operation;
use crate::{Editor, Error, Result, Saved};
use ifcnext_write::json::check_value_object;
use ifcnext_write::names::unknown_keys;
use ifcnext_write::{args, QuantityKind};
use serde_json::{json, Value as Json};
use std::path::Path;

/// Editing operations (besides the writer operations in [`WRITER_OPS`]).
pub const OPS: &[&str] = &["set_attribute", "set_property", "set_quantity", "set_material", "delete_element", "set_map_position", "remove_unused", "get", "status", "save"];
/// Writer operations an editor runs on the opened file: those of
/// [`ifcnext_write::json::OPS`] but `status` and `finish` (a test keeps the
/// two lists in step).
pub const WRITER_OPS: &[&str] = &["storey", "material", "type", "mesh", "extrusion", "element", "opening", "pset", "wall", "slab", "space", "column", "beam", "box"];

/// The keys an editor operation reads.
fn keys(op: &str) -> Option<&'static [&'static str]> {
    Some(match op {
        "set_attribute" => &["op", "id", "element", "attribute", "value", "attributes"],
        "set_property" => &["op", "id", "element", "pset", "name", "value", "properties"],
        "set_quantity" => &["op", "id", "element", "qto", "set", "name", "value", "kind", "type", "quantities"],
        "set_material" => &["op", "id", "element", "elements", "material", "category", "remove"],
        "delete_element" | "delete" => &["op", "id", "element", "ids", "elements"],
        "set_map_position" => &["op", "crs", "east", "north", "height", "rotation"],
        "remove_unused" => &["op"],
        _ => return None,
    })
}

impl Editor {
    /// An object named by id or GlobalId.
    fn object(&mut self, v: Option<&Json>, what: &str) -> Result<u64> {
        match v {
            Some(Json::Number(n)) => {
                let id = n.as_u64().ok_or_else(|| Error::refused(format!("{what} must be an id or a GlobalId")))?;
                if !self.contains(id) {
                    return Err(Error::not_found(format!("#{id} does not exist")));
                }
                Ok(id)
            }
            Some(Json::String(g)) => {
                if let Some(id) = g.strip_prefix('#').and_then(|x| x.parse::<u64>().ok()) {
                    return self.object(Some(&json!(id)), what);
                }
                self.find_guid(g).ok_or_else(|| Error::not_found(format!("no object with GlobalId {g:?}")))
            }
            _ => Err(Error::refused(format!("missing {what:?} (an id or a GlobalId)"))),
        }
    }

    /// Run one operation (see the module documentation). An operation that
    /// fails changes nothing: all its edits are undone (e.g. a `set_attribute`
    /// with several `attributes`, or a `box` whose property set is refused).
    pub fn call(&mut self, op: &str, req: &Json, bin: &[u8]) -> Result<Json> {
        match op {
            "status" => self.call_op(op, req, bin),
            "save" | "get" => {
                self.usable()?;
                self.call_op(op, req, bin)
            }
            _ => {
                let operation = if WRITER_OPS.contains(&op) { Operation::Writer } else { Operation::Edit };
                self.atomic(operation, |ed| ed.call_op(op, req, bin))
            }
        }
    }

    fn call_op(&mut self, op: &str, req: &Json, bin: &[u8]) -> Result<Json> {
        // (the writer looks at the keys of its own operations)
        if let (Some(known), Some(o)) = (keys(op), req.as_object()) {
            for w in unknown_keys(op, o.keys().map(String::as_str), known) {
                self.note(w);
            }
        }
        if !WRITER_OPS.contains(&op) {
            if let Some(w) = ifcnext_write::json::line_breaks(op, req) {
                self.note(w);
            }
        }
        match op {
            "status" => Ok(self.op_status()),
            "get" => self.op_get(req),
            "set_attribute" => self.op_set_attribute(req),
            "set_property" => self.op_set_property(req),
            "set_quantity" => self.op_set_quantity(req),
            "set_material" => self.op_set_material(req),
            "delete_element" | "delete" => self.op_delete(req),
            "set_map_position" => self.op_set_map_position(req),
            "remove_unused" => self.remove_unused().map(|u| json!({"removed": u.removed, "types": u.types})),
            "save" => self.op_save(req),
            _ if WRITER_OPS.contains(&op) => self.writer_call(op, req, bin),
            _ => Err(Error::refused(format!("unknown editor operation {op:?}"))),
        }
    }

    fn op_status(&self) -> Json {
        let (changed, added, deleted) = self.counts();
        json!({
            "path": self.path().to_string_lossy(), "schema": self.schema(), "entities": self.len(),
            "changed": changed, "added": added, "deleted": deleted, "next_id": self.next_id(), "warnings": self.warnings(),
        })
    }

    fn op_get(&mut self, req: &Json) -> Result<Json> {
        let ids = req.get("ids").and_then(Json::as_array).ok_or_else(|| Error::refused("missing array argument \"ids\""))?;
        self.flush()?;
        let recs: Vec<Json> = ids
            .iter()
            .map(|x| {
                let id = x.as_u64().ok_or_else(|| Error::refused("ids must be integers"))?;
                Ok(self.entity_value(id).unwrap_or(Json::Null))
            })
            .collect::<Result<_>>()?;
        Ok(Json::Array(recs))
    }

    fn op_set_attribute(&mut self, req: &Json) -> Result<Json> {
        let id = self.object(req.get("id").or_else(|| req.get("element")), "id")?;
        let mut set = serde_json::Map::new();
        if let Some(attrs) = req.get("attributes") {
            let o = attrs.as_object().ok_or_else(|| Error::refused("attributes must be an object {\"Name\": value}"))?;
            for (k, v) in o {
                let i = self.set_attribute(id, &json!(k), v)?;
                set.insert(k.clone(), json!(i));
            }
        } else {
            let a = args::required(req, "attribute", "set_attribute needs \"attribute\" (e.g. \"Name\") and \"value\", or \"attributes\"")?;
            let v = args::required(req, "value", "set_attribute needs \"value\" (null clears it)")?;
            let i = self.set_attribute(id, a, v)?;
            set.insert(a.as_str().map(str::to_string).unwrap_or_else(|| a.to_string()), json!(i));
        }
        Ok(json!({"id": id, "set": set}))
    }

    fn op_set_property(&mut self, req: &Json) -> Result<Json> {
        let el = self.object(req.get("element").or_else(|| req.get("id")), "element")?;
        let pset = args::required_str(req, "pset", "set_property needs \"pset\" (the property set name)")?.to_string();
        let props: Vec<(String, Json)> = match (req.get("properties"), args::optional_str(req, "name")) {
            (Some(p), _) => p.as_object().ok_or_else(|| Error::refused("properties must be an object {\"Name\": value}"))?.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            (None, Some(n)) => vec![(n.to_string(), args::required(req, "value", "set_property needs \"value\" (null removes the property)")?.clone())],
            _ => return Err(Error::refused("set_property needs \"name\" and \"value\", or \"properties\"")),
        };
        let (id, created) = self.set_properties(el, &pset, &props)?;
        Ok(json!({"element": el, "pset": if self.contains(id) { json!(id) } else { Json::Null }, "created": created}))
    }

    fn op_set_quantity(&mut self, req: &Json) -> Result<Json> {
        let el = self.object(req.get("element").or_else(|| req.get("id")), "element")?;
        let qto = args::optional_str(req, "qto").or_else(|| args::optional_str(req, "set")).ok_or_else(|| Error::refused("set_quantity needs \"qto\" (the quantity set name)"))?.to_string();
        let mut qs = vec![];
        match (req.get("quantities"), args::optional_str(req, "name")) {
            (Some(q), _) => {
                for (k, v) in q.as_object().ok_or_else(|| Error::refused("quantities must be an object {\"Name\": value}"))? {
                    let (val, kind) = quantity_arg(v, None, k)?;
                    qs.push((k.clone(), val, kind));
                }
            }
            (None, Some(n)) => {
                let v = args::required(req, "value", "set_quantity needs \"value\" (null removes the quantity)")?;
                let (val, kind) = quantity_arg(v, args::optional_str(req, "kind").or_else(|| args::optional_str(req, "type")), n)?;
                qs.push((n.to_string(), val, kind));
            }
            _ => return Err(Error::refused("set_quantity needs \"name\" and \"value\", or \"quantities\"")),
        }
        let (id, created) = self.set_quantities(el, &qto, &qs)?;
        Ok(json!({"element": el, "qto": if self.contains(id) { json!(id) } else { Json::Null }, "created": created}))
    }

    fn op_set_material(&mut self, req: &Json) -> Result<Json> {
        let mut list: Vec<Json> = req.get("element").into_iter().cloned().collect();
        if let Some(a) = req.get("elements") {
            list.extend(a.as_array().ok_or_else(|| Error::refused("elements must be an array"))?.iter().cloned());
        }
        if list.is_empty() {
            return Err(Error::refused("set_material needs \"element\" or \"elements\" (ids or GlobalIds)"));
        }
        let mut objects = list.iter().map(|v| self.object(Some(v), "element")).collect::<Result<Vec<_>>>()?;
        objects.sort_unstable();
        objects.dedup();
        // "remove": true is the null of bindings that leave null fields out
        let off = json!(null);
        let m = if req.get("remove") == Some(&json!(true)) { Some(&off) } else { req.get("material") };
        let m = m.ok_or_else(|| Error::refused("set_material needs \"material\": its name, the id of a material or layer set, or null to take it off"))?;
        let (material, created) = match m {
            Json::Null => (None, false),
            Json::String(name) if !name.starts_with('#') => {
                let (id, created) = self.material_named(name, args::optional_str(req, "category"))?;
                (Some(id), created)
            }
            _ => (Some(self.object(Some(m), "material")?), false),
        };
        self.set_material(&objects, material)?;
        Ok(json!({"elements": objects, "material": material, "created": created}))
    }

    /// The material of this name, written when the file has none.
    fn material_named(&mut self, name: &str, category: Option<&str>) -> Result<(u64, bool)> {
        if name.trim().is_empty() {
            return Err(Error::refused("the name of the material is empty"));
        }
        let known = self.ids_of("IFCMATERIAL").into_iter().find(|&id| self.args(id).is_ok_and(|a| a.first().and_then(|v| v.as_str()).as_deref() == Some(name)));
        if let Some(id) = known {
            return Ok((id, false));
        }
        let r = self.writer_call("material", &json!({"name": name, "category": category}), &[])?;
        self.flush()?;
        let id = r["id"].as_u64().ok_or_else(|| Error::refused("the material was not written"))?;
        Ok((id, true))
    }

    fn op_delete(&mut self, req: &Json) -> Result<Json> {
        let mut list: Vec<Json> = vec![];
        for k in ["id", "element"] {
            if let Some(v) = req.get(k) {
                list.push(v.clone());
            }
        }
        for k in ["ids", "elements"] {
            if let Some(a) = req.get(k) {
                list.extend(a.as_array().ok_or_else(|| Error::refused(format!("{k} must be an array")))?.iter().cloned());
            }
        }
        if list.is_empty() {
            return Err(Error::refused("delete_element needs \"id\" or \"ids\" (ids or GlobalIds)"));
        }
        let ids = list.iter().map(|v| self.object(Some(v), "id")).collect::<Result<Vec<_>>>()?;
        let d = self.delete(&ids)?;
        let mut out = json!({"deleted": d.elements, "relationships": d.relationships, "property_sets": d.property_sets, "updated": d.updated});
        if !d.without_place.is_empty() {
            out["without_place"] = json!(d.without_place);
        }
        Ok(out)
    }

    fn op_set_map_position(&mut self, req: &Json) -> Result<Json> {
        let number = |key: &str| match req.get(key) {
            None | Some(Json::Null) => Ok(None),
            Some(v) => v.as_f64().map(Some).ok_or_else(|| Error::refused(format!("{key} must be a number, got {v}"))),
        };
        let needs = |key: &str| Error::refused(format!("set_map_position needs {key:?}, the {key} coordinate of the origin of the model in metres"));
        let place = Place {
            crs: args::required_str(req, "crs", "set_map_position needs \"crs\", the coordinate reference system, such as \"EPSG:25832\"")?.to_string(),
            east: number("east")?.ok_or_else(|| needs("east"))?,
            north: number("north")?.ok_or_else(|| needs("north"))?,
            height: number("height")?.unwrap_or(0.0),
            rotation: number("rotation")?.unwrap_or(0.0),
        };
        let ids = self.set_map_position(&place)?;
        Ok(json!({"ids": ids, "crs": place.crs}))
    }

    fn op_save(&mut self, req: &Json) -> Result<Json> {
        let path = args::optional_str(req, "path").or_else(|| args::optional_str(req, "output"));
        let overwrite = match req.get("overwrite") {
            None | Some(Json::Null) => false,
            Some(v) => v.as_bool().ok_or_else(|| Error::refused("overwrite must be true or false"))?,
        };
        // the existing-file check is made when the file is created (atomically)
        let r = self.save_with(path.map(Path::new), overwrite)?;
        Ok(json!({"path": r.path.to_string_lossy(), "bytes": r.bytes, "entities": r.entities, "changed": r.changed, "added": r.added, "deleted": r.deleted}))
    }
}

/// One quantity of `set_quantity`: a number, null (remove it) or
/// `{"type"/"kind", "value"}`; `kind` is the request's kind, if any.
fn quantity_arg(v: &Json, kind: Option<&str>, name: &str) -> Result<(Option<f64>, Option<QuantityKind>)> {
    let kind = kind.map(|k| QuantityKind::parse(k).ok_or_else(|| Error::refused(format!("unknown quantity kind {k:?} (length, area, volume, count, weight, time)")))).transpose()?;
    match v {
        Json::Null => Ok((None, kind)),
        Json::Object(o) => {
            check_value_object(o, &["type", "kind", "value"]).map_err(|e| e.within(format!("quantity {name:?}")))?;
            let k = o.get("type").or_else(|| o.get("kind")).and_then(Json::as_str);
            let val = args::required(v, "value", &format!("quantity {name:?} needs a value"))?;
            let inner = if val.is_null() { None } else { Some(val.as_f64().ok_or_else(|| Error::refused(format!("quantity {name:?} must be a number")))?) };
            Ok((inner, match k {
                Some(k) => Some(QuantityKind::parse(k).ok_or_else(|| Error::refused(format!("unknown quantity kind {k:?}")))?),
                None => kind,
            }))
        }
        _ => Ok((Some(v.as_f64().ok_or_else(|| Error::refused(format!("quantity {name:?} must be a number")))?), kind)),
    }
}

/// Open `input`, run `spec["ops"]` (`[{"op":"set_property",...}, ...]`) in
/// order and save to `output` (default: `input`, replaced atomically; an
/// existing `output` is replaced). Returns `{"path","saved","results"}`. An
/// error names the operation (`ops[2] (delete_element): ...`) and nothing is
/// written. See [`edit_with`].
pub fn edit(input: &Path, output: Option<&Path>, spec: &Json) -> Result<Json> {
    edit_with(input, output, spec, true)
}

/// As [`edit`]; without `overwrite`, an existing `output` (other than
/// `input`) is an error, checked when the file is created. `input` (and
/// `output`) stay locked from opening to saving, so concurrent edits of one
/// file in this process run one after the other and none is lost.
pub fn edit_with(input: &Path, output: Option<&Path>, spec: &Json, overwrite: bool) -> Result<Json> {
    let mut ed = None;
    let results = run(spec, || Ok(ed.insert(Editor::open_locked(input, output)?)))?;
    let ed = ed.as_mut().ok_or_else(|| Error::refused("nothing was opened"))?;
    let r = ed.save_with(output, overwrite)?;
    Ok(json!({"path": r.path.to_string_lossy(), "saved": saved_json(&r, ed), "results": results}))
}

/// What [`edit_with`] would do, without writing anything: `{"would_save",
/// "changes": [{"id","before"?,"after"?}], "changes_total", "results"}` with the
/// first `limit` changed statements. It fails as the edit would.
pub fn preview(input: &Path, spec: &Json, limit: usize) -> Result<Json> {
    /// Characters shown of a statement (some list thousands of ids).
    const SHOWN: usize = 400;
    let short = |s: &Option<String>| s.as_ref().map(|s| if s.chars().count() > SHOWN { s.chars().take(SHOWN).chain(['…']).collect() } else { s.clone() });
    let mut ed = None;
    let results = run(spec, || Ok(ed.insert(Editor::open(input)?)))?;
    let ed = ed.as_mut().ok_or_else(|| Error::refused("nothing was opened"))?;
    let (r, changes) = ed.preview(limit)?;
    let changes: Vec<Json> = changes.iter().map(|c| json!({"id": c.id, "before": short(&c.before), "after": short(&c.after)})).collect();
    Ok(json!({"would_save": saved_json(&r, ed), "changes": changes, "changes_total": r.changed + r.added + r.deleted, "results": results}))
}

fn saved_json(r: &Saved, ed: &Editor) -> Json {
    json!({"bytes": r.bytes, "entities": r.entities, "changed": r.changed, "added": r.added, "deleted": r.deleted, "warnings": ed.warnings()})
}

/// Run `spec["ops"]` on the editor `open` gives: the reply of each.
fn run<'a>(spec: &Json, open: impl FnOnce() -> Result<&'a mut Editor>) -> Result<Vec<Json>> {
    let ops = spec.get("ops").and_then(Json::as_array).ok_or_else(|| Error::refused("the spec needs \"ops\": [{\"op\": \"set_property\", ...}, ...]"))?;
    let ed = open()?;
    let mut results = Vec::with_capacity(ops.len());
    for (i, o) in ops.iter().enumerate() {
        let op = o.get("op").and_then(Json::as_str).ok_or_else(|| Error::refused(format!("ops[{i}] has no \"op\"")))?;
        if op == "save" {
            return Err(Error::refused(format!("ops[{i}]: \"save\" is implied (the output path is given separately)")));
        }
        results.push(ed.call(op, o, &[]).map_err(|e| e.within(format!("ops[{i}] ({op})")))?);
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writer_ops_are_the_writers_but_status_and_finish() {
        let expected: Vec<&str> = ifcnext_write::json::OPS.iter().copied().filter(|op| !matches!(*op, "status" | "finish")).collect();
        assert_eq!(WRITER_OPS, expected.as_slice());
        // an editor operation of the same name would hide the writer's
        assert!(OPS.iter().all(|op| !WRITER_OPS.contains(op)));
    }
}
