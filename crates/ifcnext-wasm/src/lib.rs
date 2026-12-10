//! ifcnext in the browser: open an `.ifc` from bytes and get render-ready
//! geometry, properties and queries, with no conversion step and no server.
//!
//! Build: `cargo build -p ifcnext-wasm --target wasm32-unknown-unknown --release`
//! (no wasm-bindgen; `bindings/web/ifcnext.js` is the JavaScript side).
//!
//! # Geometry buffer ([`meshes`])
//!
//! ```text
//! u32 json_len | json (UTF-8) | padding to 4 | batch 0 data | batch 1 data
//! ```
//! The JSON is `{"offset":[x,y,z], "batches":[{vertices, triangles, position,
//! color, index}], "products":[{id, guid, type, name, ranges:[[batch, v0, vn,
//! t0, tn], ..]}], "errors":[{id, error}]}`. Batch 0 is opaque, batch 1
//! transparent. Per batch, at the byte offsets given: positions `f32 x3` per
//! vertex (metres, Y up, minus `offset`), colours `u8 x4` (RGBA) per vertex,
//! indices `u32 x3` per triangle. A product's vertices and triangles are
//! contiguous in each batch, so a picked triangle maps back to its product
//! and a product can be recoloured or hidden in place.

use ifcnext::export::{color_of, ExportOptions};
use ifcnext::geom::{Kernel, Settings};
use ifcnext::math::{Tf, V3};
use ifcnext::meta;
use ifcnext::{FxMap, Model};
use ifcnext_ops::ops::model::ModelObj;
use ifcnext_ops::Object;
use serde_json::{json, Value as Json};

/// Open a model from the bytes of an `.ifc` file (STEP).
pub fn open(bytes: Vec<u8>) -> Result<Model, String> {
    Model::from_bytes(bytes).map_err(|e| e.to_string())
}

fn strings(opts: &Json, key: &str) -> Option<Vec<String>> {
    match opts.get(key)? {
        Json::Array(a) => Some(a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()),
        Json::String(s) => Some(s.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect()),
        _ => None,
    }
}

#[derive(Default)]
struct Batch {
    pos: Vec<f32>,
    col: Vec<u8>,
    idx: Vec<u32>,
}

/// Tessellate every product into the geometry buffer described in the crate docs.
///
/// `opts`: `{"types"?: [..], "exclude"?: [..], "center"?: bool}`. `types` keeps
/// only those entity types, `exclude` replaces the default exclusions (openings
/// and spaces), `center` (default true) moves the model's centre to the origin,
/// which keeps georeferenced models precise in float32.
pub fn meshes(m: &Model, opts: &Json) -> Vec<u8> {
    let mut settings = Settings { include: strings(opts, "types").unwrap_or_default(), ..Settings::default() };
    if let Some(ex) = strings(opts, "exclude") {
        settings.exclude = ex;
    }
    let center = opts.get("center").and_then(Json::as_bool).unwrap_or(true);
    let k = Kernel::new(m, settings);
    let mut shapes = Vec::new();
    let mut errors = Vec::new();
    for id in k.products() {
        match k.shape(id) {
            Ok(Some(s)) => shapes.push(s),
            Ok(None) => {}
            Err(e) => errors.push(json!({"id": id, "error": e.to_string()})),
        }
    }
    let mut o = ExportOptions { scale: k.length_unit, y_up: true, offset: V3::ZERO };
    if center {
        let (mut lo, mut hi) = (None::<V3>, None::<V3>);
        for s in &shapes {
            let tf = Tf::scale(k.length_unit).mul(&s.placement);
            for p in &s.parts {
                if let Some((a, b)) = p.mesh.bbox() {
                    for q in [a, b] {
                        let w = tf.point(q);
                        lo = Some(lo.map_or(w, |l| l.min(w)));
                        hi = Some(hi.map_or(w, |h| h.max(w)));
                    }
                }
            }
        }
        if let (Some(l), Some(h)) = (lo, hi) {
            o.offset = (l + h) * 0.5;
        }
    }

    let mut batches = [Batch::default(), Batch::default()];
    let mut products = Vec::with_capacity(shapes.len());
    for s in &shapes {
        let tf = o.world(s);
        let start: Vec<(usize, usize)> = batches.iter().map(|b| (b.pos.len() / 3, b.idx.len() / 3)).collect();
        for p in &s.parts {
            if p.mesh.tri.is_empty() {
                continue;
            }
            let c = color_of(p.color, &s.ty);
            let b = &mut batches[usize::from(c[3] < 0.999)];
            let v0 = (b.pos.len() / 3) as u32;
            let rgba = c.map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8);
            for &q in &p.mesh.pos {
                b.pos.extend_from_slice(&tf.point(q).to_f32());
                b.col.extend_from_slice(&rgba);
            }
            for t in &p.mesh.tri {
                b.idx.extend(t.iter().map(|i| v0 + i));
            }
        }
        let ranges: Vec<Json> = batches
            .iter()
            .zip(&start)
            .enumerate()
            .filter_map(|(i, (b, &(v0, t0)))| {
                let (vn, tn) = (b.pos.len() / 3 - v0, b.idx.len() / 3 - t0);
                (tn > 0).then(|| json!([i, v0, vn, t0, tn]))
            })
            .collect();
        if !ranges.is_empty() {
            products.push(json!({"id": s.id, "guid": s.guid, "type": s.ty, "name": s.name, "ranges": ranges}));
        }
    }

    // byte layout: the JSON's length is needed before the offsets inside it are known,
    // so the offsets count from the start of the data section, which follows the header
    let mut data_len = 0usize;
    let mut info = Vec::new();
    for b in &batches {
        let (nv, nt) = (b.pos.len() / 3, b.idx.len() / 3);
        let position = data_len;
        data_len += nv * 12;
        let color = data_len;
        data_len += (nv * 4 + 3) & !3;
        let index = data_len;
        data_len += nt * 12;
        info.push(json!({"vertices": nv, "triangles": nt, "position": position, "color": color, "index": index}));
    }
    let c = o.offset;
    let head = json!({
        "offset": [c.x, c.z, -c.y], // Z-up offset in the buffer's Y-up frame
        "batches": info,
        "products": products,
        "errors": errors,
    })
    .to_string();
    let data_start = (4 + head.len() + 3) & !3;
    let mut out = Vec::with_capacity(data_start + data_len);
    out.extend_from_slice(&(head.len() as u32).to_le_bytes());
    out.extend_from_slice(head.as_bytes());
    out.resize(data_start, b' ');
    for b in &batches {
        for f in &b.pos {
            out.extend_from_slice(&f.to_le_bytes());
        }
        out.extend_from_slice(&b.col);
        out.resize((out.len() + 3) & !3, 0);
        for i in &b.idx {
            out.extend_from_slice(&i.to_le_bytes());
        }
    }
    out
}

/// One product's attributes and property sets:
/// `{"entity": {..}, "properties": {..}}` (`entity` as in the `get` operation).
pub fn properties(m: &Model, psets: &FxMap<u64, Vec<u64>>, id: u64) -> String {
    let entity = m.get(id).map(|e| ifcnext_ops::ops::model::entity_json(&e)).unwrap_or_else(|| "null".into());
    format!(r#"{{"entity":{},"properties":{}}}"#, entity, meta::properties_json(m, psets, id))
}

/// An open model and what the browser asks of it.
pub struct Doc {
    obj: ModelObj,
    psets: Option<FxMap<u64, Vec<u64>>>,
}

impl Doc {
    pub fn new(model: Model) -> Doc {
        Doc { obj: ModelObj { path: String::new(), model }, psets: None }
    }
    pub fn model(&self) -> &Model {
        &self.obj.model
    }
    pub fn properties(&mut self, id: u64) -> String {
        let m = &self.obj.model;
        let psets = self.psets.get_or_insert_with(|| meta::pset_index(m));
        properties(m, psets, id)
    }
    /// The one-reply operations of the C ABI and HTTP API: `info`, `count`, `group`, `get`.
    pub fn call(&self, req: &Json) -> Result<String, String> {
        let op = req.get("op").and_then(Json::as_str).ok_or("missing \"op\"")?;
        if !matches!(op, "info" | "count" | "group" | "get") {
            return Err(format!("operation {op:?} is not available in the browser (use info, count, group or get)"));
        }
        let out = self.obj.call(op, req, &[]).map_err(|e| e.to_json().to_string())?;
        Ok(String::from_utf8_lossy(&out.json).into_owned())
    }
}

#[cfg(target_arch = "wasm32")]
mod exports {
    //! The module's exports. Every call that fails returns 0 and leaves a
    //! `{"error":{"code","message"}}` JSON in the result buffer.
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;

    thread_local! {
        static DOCS: RefCell<HashMap<u32, Doc>> = RefCell::new(HashMap::new());
        static NEXT: Cell<u32> = const { Cell::new(1) };
        static RESULT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    }

    fn set_result(b: Vec<u8>) {
        RESULT.with(|r| *r.borrow_mut() = b);
    }
    fn fail(code: &str, msg: &str) -> u32 {
        set_result(json!({"error": {"code": code, "message": msg}}).to_string().into_bytes());
        0
    }
    /// Take back a buffer the host filled after `ifc_alloc`.
    unsafe fn take(ptr: *mut u8, len: usize) -> Vec<u8> {
        if len == 0 {
            return Vec::new();
        }
        Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)).into_vec()
    }
    fn with_doc(h: u32, f: impl FnOnce(&mut Doc) -> Result<Vec<u8>, String>) -> u32 {
        let r = DOCS.with(|d| d.borrow_mut().get_mut(&h).map(f));
        match r {
            None => fail("bad_handle", "no open model with this handle"),
            Some(Ok(b)) => {
                set_result(b);
                1
            }
            Some(Err(e)) if e.starts_with("{\"error\"") => {
                set_result(e.into_bytes());
                0
            }
            Some(Err(e)) => fail("bad_request", &e),
        }
    }

    /// Memory for `len` bytes the host writes into, handed back by the next call.
    #[no_mangle]
    pub extern "C" fn ifc_alloc(len: usize) -> *mut u8 {
        if len == 0 {
            return std::ptr::NonNull::dangling().as_ptr();
        }
        Box::into_raw(vec![0u8; len].into_boxed_slice()) as *mut u8
    }
    /// Release memory from `ifc_alloc` that was not handed to a call.
    #[no_mangle]
    pub unsafe extern "C" fn ifc_free(ptr: *mut u8, len: usize) {
        drop(take(ptr, len));
    }
    #[no_mangle]
    pub extern "C" fn ifc_result_ptr() -> *const u8 {
        RESULT.with(|r| r.borrow().as_ptr())
    }
    #[no_mangle]
    pub extern "C" fn ifc_result_len() -> usize {
        RESULT.with(|r| r.borrow().len())
    }
    /// Open the `.ifc` in `ptr[..len]` (ownership passes to the model): a handle, or 0.
    #[no_mangle]
    pub unsafe extern "C" fn ifc_open(ptr: *mut u8, len: usize) -> u32 {
        match open(take(ptr, len)) {
            Ok(m) => {
                let h = NEXT.with(|n| {
                    let h = n.get();
                    n.set(h + 1);
                    h
                });
                DOCS.with(|d| d.borrow_mut().insert(h, Doc::new(m)));
                set_result(Vec::new());
                h
            }
            Err(e) => fail("ifc", &e),
        }
    }
    #[no_mangle]
    pub extern "C" fn ifc_close(h: u32) {
        DOCS.with(|d| d.borrow_mut().remove(&h));
    }
    /// Geometry buffer (see the crate docs); options JSON in `ptr[..len]`.
    #[no_mangle]
    pub unsafe extern "C" fn ifc_meshes(h: u32, ptr: *mut u8, len: usize) -> u32 {
        let req = take(ptr, len);
        let opts: Json = if req.is_empty() { json!({}) } else { serde_json::from_slice(&req).unwrap_or(json!({})) };
        with_doc(h, |d| Ok(meshes(d.model(), &opts)))
    }
    /// `{"entity","properties"}` JSON of one product (`id` is a STEP id).
    #[no_mangle]
    pub extern "C" fn ifc_properties(h: u32, id: f64) -> u32 {
        with_doc(h, |d| Ok(d.properties(id as u64).into_bytes()))
    }
    /// Run `{"op": "info" | "count" | "group" | "get", ..}` from `ptr[..len]`; JSON reply.
    #[no_mangle]
    pub unsafe extern "C" fn ifc_call(h: u32, ptr: *mut u8, len: usize) -> u32 {
        let req = take(ptr, len);
        let req: Json = match serde_json::from_slice(&req) {
            Ok(v) => v,
            Err(e) => return fail("bad_request", &format!("request is not JSON: {e}")),
        };
        with_doc(h, |d| d.call(&req).map(String::into_bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Model {
        let p = concat!(env!("CARGO_MANIFEST_DIR"), "/../ifcnext/tests/data/wall_opening.ifc");
        open(std::fs::read(p).unwrap()).unwrap()
    }

    fn head(buf: &[u8]) -> (Json, usize) {
        let n = u32::from_le_bytes(buf[..4].try_into().unwrap()) as usize;
        let j: Json = serde_json::from_slice(&buf[4..4 + n]).unwrap();
        (j, (4 + n + 3) & !3)
    }

    #[test]
    fn mesh_buffer_is_consistent() {
        let m = sample();
        let buf = meshes(&m, &json!({}));
        let (j, data) = head(&buf);
        assert_eq!(data % 4, 0);
        let products = j["products"].as_array().unwrap();
        assert!(!products.is_empty(), "{j}");
        let b = &j["batches"][0];
        let (nv, nt) = (b["vertices"].as_u64().unwrap() as usize, b["triangles"].as_u64().unwrap() as usize);
        assert!(nv > 0 && nt > 0);
        // every index points at a vertex of its batch, and ranges tile the batch
        let idx = data + b["index"].as_u64().unwrap() as usize;
        for k in 0..nt * 3 {
            let i = u32::from_le_bytes(buf[idx + 4 * k..idx + 4 * k + 4].try_into().unwrap()) as usize;
            assert!(i < nv);
        }
        let covered: u64 = products.iter().flat_map(|p| p["ranges"].as_array().unwrap()).filter(|r| r[0] == 0).map(|r| r[4].as_u64().unwrap()).sum();
        assert_eq!(covered as usize, nt);
        let b1 = &j["batches"][1];
        let end = data + b1["index"].as_u64().unwrap() as usize + b1["triangles"].as_u64().unwrap() as usize * 12;
        assert_eq!(end, buf.len());
        // centred: the positions straddle the origin
        let pos = data + b["position"].as_u64().unwrap() as usize;
        let xs: Vec<f32> = (0..nv).map(|v| f32::from_le_bytes(buf[pos + 12 * v..pos + 12 * v + 4].try_into().unwrap())).collect();
        assert!(xs.iter().any(|x| *x < 0.0) && xs.iter().any(|x| *x > 0.0));
    }

    #[test]
    fn types_filter_and_properties() {
        let m = sample();
        let (j, _) = head(&meshes(&m, &json!({"types": ["IfcWall"]})));
        let products = j["products"].as_array().unwrap();
        assert!(products.iter().all(|p| p["type"].as_str().unwrap().starts_with("IFCWALL")), "{j}");
        let id = products[0]["id"].as_u64().unwrap();
        let mut d = Doc::new(m);
        let p: Json = serde_json::from_str(&d.properties(id)).unwrap();
        assert_eq!(p["entity"]["id"], id, "{p}");
        let c: Json = serde_json::from_str(&d.call(&json!({"op": "count", "types": ["IfcWall"]})).unwrap()).unwrap();
        assert!(c["count"].as_u64().unwrap() >= 1);
        assert!(d.call(&json!({"op": "elements"})).is_err());
    }
}
