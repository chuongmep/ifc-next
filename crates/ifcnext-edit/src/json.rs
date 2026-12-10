//! JSON operations on an [`Editor`]: the `editor.open` object of the C ABI,
//! the static `edit` operation, `ifcnext edit` and the MCP tool `ifc_edit`
//! all run [`Editor::call`] (see docs/ABI.md, "Editor").
//!
//! | op | request | reply |
//! |---|---|---|
//! | `set_attribute` | `id` (or `element`), `attribute` (name or index), `value`; or `attributes` {name: value} | `{"id","set":{name: index}}` |
//! | `set_property` | `element`, `pset`, `name` + `value`, or `properties` {name: value} | `{"element","pset","created"}` |
//! | `set_quantity` | `element`, `qto`, `name` + `value` (+ `kind`?), or `quantities` {name: value or {type,value}} | `{"element","qto","created"}` |
//! | `delete_element` | `id` / `ids` / `element` (ids or GlobalIds) | `{"deleted":[ids],"relationships","property_sets","updated"}` |
//! | `get` | `ids` | `[{"id","type","args"} or null]` |
//! | `status` | | `{"path","schema","entities","changed","added","deleted","next_id"}` |
//! | `save` | `path`? (default: in place, atomically), `overwrite`? | `{"path","bytes","entities","changed","added","deleted"}` |
//! | writer ops | `storey`, `material`, `type`, `mesh`, `extrusion`, `element`, `opening`, `pset`, `wall`, `slab`, `space`, `column`, `beam`, `box` | as for writers |

use crate::{Editor, Error, Result};
use ifcnext_write::{args, QuantityKind};
use serde_json::{json, Value as Json};
use std::path::Path;

/// Editing operations (besides the writer operations in [`WRITER_OPS`]).
pub const OPS: &[&str] = &["set_attribute", "set_property", "set_quantity", "delete_element", "get", "status", "save"];
/// Writer operations an editor runs on the opened file: those of
/// [`ifcnext_write::json::OPS`] but `status` and `finish` (a test keeps the
/// two lists in step).
pub const WRITER_OPS: &[&str] = &["storey", "material", "type", "mesh", "extrusion", "element", "opening", "pset", "wall", "slab", "space", "column", "beam", "box"];

impl Editor {
    /// An object named by id or GlobalId.
    fn object(&mut self, v: Option<&Json>, what: &str) -> Result<u64> {
        match v {
            Some(Json::Number(n)) => {
                let id = n.as_u64().ok_or_else(|| Error(format!("{what} must be an id or a GlobalId")))?;
                if !self.contains(id) {
                    return Err(Error(format!("#{id} does not exist")));
                }
                Ok(id)
            }
            Some(Json::String(g)) => {
                if let Some(id) = g.strip_prefix('#').and_then(|x| x.parse::<u64>().ok()) {
                    return self.object(Some(&json!(id)), what);
                }
                self.find_guid(g).ok_or_else(|| Error(format!("no object with GlobalId {g:?}")))
            }
            _ => Err(Error(format!("missing {what:?} (an id or a GlobalId)"))),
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
            _ => self.atomic(WRITER_OPS.contains(&op), |ed| ed.call_op(op, req, bin)),
        }
    }

    fn call_op(&mut self, op: &str, req: &Json, bin: &[u8]) -> Result<Json> {
        match op {
            "status" => {
                let (changed, added, deleted) = self.counts();
                Ok(json!({
                    "path": self.path().to_string_lossy(), "schema": self.schema(), "entities": self.len(),
                    "changed": changed, "added": added, "deleted": deleted, "next_id": self.next_id(), "warnings": self.warnings(),
                }))
            }
            "get" => {
                let ids = req.get("ids").and_then(Json::as_array).ok_or_else(|| Error("missing array argument \"ids\"".into()))?;
                self.flush()?;
                let recs: Vec<Json> = ids
                    .iter()
                    .map(|x| {
                        let id = x.as_u64().ok_or_else(|| Error("ids must be integers".into()))?;
                        Ok(self.entity_json(id).map(|s| serde_json::from_str(&s).unwrap_or(Json::Null)).unwrap_or(Json::Null))
                    })
                    .collect::<Result<_>>()?;
                Ok(Json::Array(recs))
            }
            "set_attribute" => {
                let id = self.object(req.get("id").or_else(|| req.get("element")), "id")?;
                let mut set = serde_json::Map::new();
                if let Some(attrs) = req.get("attributes") {
                    let o = attrs.as_object().ok_or_else(|| Error("attributes must be an object {\"Name\": value}".into()))?;
                    for (k, v) in o {
                        let i = self.set_attribute(id, &json!(k), v)?;
                        set.insert(k.clone(), json!(i));
                    }
                } else {
                    let a = args::req(req, "attribute", "set_attribute needs \"attribute\" (e.g. \"Name\") and \"value\", or \"attributes\"")?;
                    let v = args::req(req, "value", "set_attribute needs \"value\" (null clears it)")?;
                    let i = self.set_attribute(id, a, v)?;
                    set.insert(a.as_str().map(str::to_string).unwrap_or_else(|| a.to_string()), json!(i));
                }
                Ok(json!({"id": id, "set": set}))
            }
            "set_property" => {
                let el = self.object(req.get("element").or_else(|| req.get("id")), "element")?;
                let pset = args::req_str(req, "pset", "set_property needs \"pset\" (the property set name)")?.to_string();
                let props: Vec<(String, Json)> = match (req.get("properties"), args::str(req, "name")) {
                    (Some(p), _) => p.as_object().ok_or_else(|| Error("properties must be an object {\"Name\": value}".into()))?.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
                    (None, Some(n)) => vec![(n.to_string(), args::req(req, "value", "set_property needs \"value\" (null removes the property)")?.clone())],
                    _ => return Err(Error("set_property needs \"name\" and \"value\", or \"properties\"".into())),
                };
                let (id, created) = self.set_properties(el, &pset, &props)?;
                Ok(json!({"element": el, "pset": if self.contains(id) { json!(id) } else { Json::Null }, "created": created}))
            }
            "set_quantity" => {
                let el = self.object(req.get("element").or_else(|| req.get("id")), "element")?;
                let qto = args::str(req, "qto").or_else(|| args::str(req, "set")).ok_or_else(|| Error("set_quantity needs \"qto\" (the quantity set name)".into()))?.to_string();
                let one = |v: &Json, kind: Option<&str>, name: &str| -> Result<(Option<f64>, Option<QuantityKind>)> {
                    let kind = kind.map(|k| QuantityKind::parse(k).ok_or_else(|| Error(format!("unknown quantity kind {k:?} (length, area, volume, count, weight, time)")))).transpose()?;
                    match v {
                        Json::Null => Ok((None, kind)),
                        Json::Object(o) => {
                            let k = o.get("type").or_else(|| o.get("kind")).and_then(Json::as_str);
                            let val = args::req(v, "value", &format!("quantity {name:?} needs a value"))?;
                            let inner = if val.is_null() { None } else { Some(val.as_f64().ok_or_else(|| Error(format!("quantity {name:?} must be a number")))?) };
                            Ok((inner, match k {
                                Some(k) => Some(QuantityKind::parse(k).ok_or_else(|| Error(format!("unknown quantity kind {k:?}")))?),
                                None => kind,
                            }))
                        }
                        _ => Ok((Some(v.as_f64().ok_or_else(|| Error(format!("quantity {name:?} must be a number")))?), kind)),
                    }
                };
                let mut qs = vec![];
                match (req.get("quantities"), args::str(req, "name")) {
                    (Some(q), _) => {
                        for (k, v) in q.as_object().ok_or_else(|| Error("quantities must be an object {\"Name\": value}".into()))? {
                            let (val, kind) = one(v, None, k)?;
                            qs.push((k.clone(), val, kind));
                        }
                    }
                    (None, Some(n)) => {
                        let v = args::req(req, "value", "set_quantity needs \"value\" (null removes the quantity)")?;
                        let (val, kind) = one(v, args::str(req, "kind").or_else(|| args::str(req, "type")), n)?;
                        qs.push((n.to_string(), val, kind));
                    }
                    _ => return Err(Error("set_quantity needs \"name\" and \"value\", or \"quantities\"".into())),
                }
                let (id, created) = self.set_quantities(el, &qto, &qs)?;
                Ok(json!({"element": el, "qto": if self.contains(id) { json!(id) } else { Json::Null }, "created": created}))
            }
            "delete_element" | "delete" => {
                let mut list: Vec<Json> = vec![];
                for k in ["id", "element"] {
                    if let Some(v) = req.get(k) {
                        list.push(v.clone());
                    }
                }
                for k in ["ids", "elements"] {
                    if let Some(a) = req.get(k) {
                        list.extend(a.as_array().ok_or_else(|| Error(format!("{k} must be an array")))?.iter().cloned());
                    }
                }
                if list.is_empty() {
                    return Err(Error("delete_element needs \"id\" or \"ids\" (ids or GlobalIds)".into()));
                }
                let ids = list.iter().map(|v| self.object(Some(v), "id")).collect::<Result<Vec<_>>>()?;
                let d = self.delete(&ids)?;
                Ok(json!({"deleted": d.elements, "relationships": d.relationships, "property_sets": d.property_sets, "updated": d.updated}))
            }
            "save" => {
                let path = args::str(req, "path").or_else(|| args::str(req, "output"));
                let overwrite = match req.get("overwrite") {
                    None | Some(Json::Null) => false,
                    Some(v) => v.as_bool().ok_or_else(|| Error("overwrite must be true or false".into()))?,
                };
                // the existing-file check is made when the file is created (atomically)
                let r = self.save_with(path.map(Path::new), overwrite)?;
                Ok(json!({"path": r.path.to_string_lossy(), "bytes": r.bytes, "entities": r.entities, "changed": r.changed, "added": r.added, "deleted": r.deleted}))
            }
            _ if WRITER_OPS.contains(&op) => self.writer_call(op, req, bin),
            _ => Err(Error(format!("unknown editor operation {op:?}"))),
        }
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
    let ops = spec.get("ops").and_then(Json::as_array).ok_or_else(|| Error("the spec needs \"ops\": [{\"op\": \"set_property\", ...}, ...]".into()))?;
    let mut ed = Editor::open_locked(input, output)?;
    let mut results = Vec::with_capacity(ops.len());
    for (i, o) in ops.iter().enumerate() {
        let op = o.get("op").and_then(Json::as_str).ok_or_else(|| Error(format!("ops[{i}] has no \"op\"")))?;
        if op == "save" {
            return Err(Error(format!("ops[{i}]: \"save\" is implied (the output path is given separately)")));
        }
        results.push(ed.call(op, o, &[]).map_err(|e| Error(format!("ops[{i}] ({op}): {}", e.0)))?);
    }
    let r = ed.save_with(output, overwrite)?;
    Ok(json!({
        "path": r.path.to_string_lossy(),
        "saved": {"bytes": r.bytes, "entities": r.entities, "changed": r.changed, "added": r.added, "deleted": r.deleted, "warnings": ed.warnings()},
        "results": results,
    }))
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
