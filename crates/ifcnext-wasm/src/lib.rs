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
//!
//! # Conversion ([`Doc::convert`])
//!
//! ```text
//! u32 json_len | report json (UTF-8) | the converted file
//! ```
//! The report is that of the `convert` operation (`{format, files: [], bytes,
//! tables, geometry, warnings, seconds}`); every format that fits in one file
//! (all but obj and duckdb) can be made, see `ifcnext_convert::convert_bytes`.
//!
//! # Logging
//!
//! The shared logger of `ifcnext_ops::log` runs with its ring buffer only
//! (the module has no imports: nothing is printed). `ifc_static` runs the
//! operations that need no model, `log` and `diagnostics` among them, which
//! read it; `ifc_now` gives the module the time for its records.

mod alloc;
mod buffer;
mod stream;
pub use stream::MeshStream;

use buffer::{align4, start_buffer, Batch, OPAQUE_ALPHA};
use ifcnext::export::{center as center_of, color_of, ExportOptions};
use ifcnext::geom::{Kernel, Settings, Shape};
use ifcnext::math::{Transform, V3};
use ifcnext::meta;
use ifcnext::{FxMap, Model};
use ifcnext_ops::args::str_list;
use ifcnext_ops::ops::model::{elements_array, ModelObj, OpKind, MODEL_OPS};
use ifcnext_ops::{ErrorCode, OpError, Out};
use rayon::prelude::*;
use serde_json::{json, Value as Json};

/// Open a model from the bytes of an `.ifc` file (STEP).
pub fn open(bytes: Vec<u8>) -> Result<Model, OpError> {
    Ok(Model::from_bytes(bytes)?)
}

/// Bytes per vertex position (`f32 x3`), per vertex colour (`u8 x4`), per triangle (`u32 x3`).
const POSITION_BYTES: usize = 12;
const COLOR_BYTES: usize = 4;
const TRIANGLE_BYTES: usize = 12;

/// The kernel settings of a geometry call: its `types` and `exclude` options.
fn kernel_settings(opts: &Json) -> Result<Settings, OpError> {
    let mut settings = Settings { include: str_list(opts, "types")?.unwrap_or_default(), ..Settings::default() };
    if let Some(exclude) = str_list(opts, "exclude")? {
        settings.exclude = exclude;
    }
    Ok(settings)
}

/// Tessellate every product into the geometry buffer described in the crate docs.
///
/// `opts`: `{"types"?: [..], "exclude"?: [..], "center"?: bool}` (a list may
/// also be one comma-separated string; anything else is `bad_request`). `types` keeps
/// only those entity types, `exclude` replaces the default exclusions (openings
/// and spaces), `center` (default true) moves the model's centre to the origin,
/// which keeps georeferenced models precise in float32.
pub fn meshes(m: &Model, opts: &Json) -> Result<Vec<u8>, OpError> {
    let settings = kernel_settings(opts)?;
    let center = opts.get("center").and_then(Json::as_bool).unwrap_or(true);
    let k = Kernel::new(m, settings);
    let mut shapes = Vec::new();
    let mut errors = Vec::new();
    // on all threads of a threaded build; in the order of the ids either way
    let built: Vec<_> = k.products().into_par_iter().map(|id| (id, k.shape(id).map(|s| s.map(drawn)))).collect();
    for (id, shape) in built {
        match shape {
            Ok(Some(s)) => shapes.push(s),
            Ok(None) => {}
            Err(e) => errors.push(json!({"id": id, "error": e.to_string()})),
        }
    }
    let mut o = ExportOptions { scale: k.length_unit, y_up: true, offset: V3::ZERO };
    if center {
        o.offset = center_of(&shapes, k.length_unit);
    }

    let mut batches = [Batch::default(), Batch::default()];
    let mut products = Vec::with_capacity(shapes.len());
    for s in &shapes {
        let ranges = add_shape(&mut batches, s, &o.world(s));
        if !ranges.is_empty() {
            products.push(json!({"id": s.id, "guid": s.guid, "type": s.ty, "name": s.name, "ranges": ranges}));
        }
    }

    let (layout, data_len) = batch_layout(&batches);
    let c = o.offset;
    let head = json!({
        "offset": [c.x, c.z, -c.y], // Z-up offset in the buffer's Y-up frame
        "batches": layout,
        "products": products,
        "errors": errors,
    })
    .to_string();
    let mut out = start_buffer(&head, data_len);
    for b in &batches {
        for f in &b.pos {
            out.extend_from_slice(&f.to_le_bytes());
        }
        out.extend_from_slice(&b.col);
        out.resize(align4(out.len()), 0);
        for i in &b.idx {
            out.extend_from_slice(&i.to_le_bytes());
        }
    }
    Ok(out)
}

/// `s` with a single colour per part.
fn drawn(s: Shape) -> Shape {
    match s.by_colour() {
        std::borrow::Cow::Owned(c) => c,
        std::borrow::Cow::Borrowed(_) => s,
    }
}

/// Add the parts of `s`, placed by `world`, to the batches. Returns its
/// `ranges` (see the crate docs): one for each batch it has triangles in.
fn add_shape(batches: &mut [Batch<f32>; 2], s: &Shape, world: &Transform) -> Vec<Json> {
    let start = batches.each_ref().map(|b| (b.vertices(), b.triangles()));
    for p in &s.parts {
        if p.mesh.tri.is_empty() {
            continue;
        }
        let c = color_of(p.color, &s.ty);
        let b = &mut batches[usize::from(c[3] < OPAQUE_ALPHA)];
        let v0 = b.vertices() as u32;
        let rgba = c.map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8);
        for &q in &p.mesh.pos {
            b.pos.extend_from_slice(&world.point(q).to_f32());
            b.col.extend_from_slice(&rgba);
        }
        for t in &p.mesh.tri {
            b.idx.extend(t.iter().map(|i| v0 + i));
        }
    }
    let mut ranges = Vec::new();
    for (i, (b, (v0, t0))) in batches.iter().zip(start).enumerate() {
        let (vertices, triangles) = (b.vertices() - v0, b.triangles() - t0);
        if triangles > 0 {
            ranges.push(json!([i, v0, vertices, t0, triangles]));
        }
    }
    ranges
}

/// Where the arrays of each batch go, and the length of them all. The JSON's
/// length is needed before the offsets inside it are known, so they count
/// from the start of the data section, which follows it.
fn batch_layout(batches: &[Batch<f32>]) -> (Vec<Json>, usize) {
    let mut data_len = 0usize;
    let mut layout = Vec::new();
    for b in batches {
        let (vertices, triangles) = (b.vertices(), b.triangles());
        let position = data_len;
        let color = position + vertices * POSITION_BYTES;
        let index = color + align4(vertices * COLOR_BYTES);
        data_len = index + triangles * TRIANGLE_BYTES;
        layout.push(json!({"vertices": vertices, "triangles": triangles, "position": position, "color": color, "index": index}));
    }
    (layout, data_len)
}

/// One product's attributes and property sets:
/// `{"entity": {..}, "properties": {..}}` (`entity` as in the `get` operation).
pub fn properties(m: &Model, psets: &FxMap<u64, Vec<u64>>, id: u64) -> String {
    let entity = m.get(id).map(|e| ifcnext_ops::ops::model::entity_json(&e)).unwrap_or_else(|| "null".into());
    format!(r#"{{"entity":{},"properties":{}}}"#, entity, meta::properties_json(m, psets, id))
}

/// The operations `ifc_static` runs (they need no model). `convert` there
/// only lists the formats (`{"formats": true}`); a model converts with
/// `ifc_convert`.
pub const STATIC_OPS: &[&str] = &["version", "log", "diagnostics", "convert", "validate_check"];

/// Run `{"op": "version" | "log" | "diagnostics", ..}`, which need no model.
pub fn call_static(req: &Json) -> Result<String, OpError> {
    let op = req.get("op").and_then(Json::as_str).ok_or_else(|| OpError::new(ErrorCode::BadRequest, "missing \"op\""))?;
    if !STATIC_OPS.contains(&op) {
        return Err(OpError::new(ErrorCode::BadRequest, format!("operation {op:?} needs a model (without one: {})", STATIC_OPS.join(", "))));
    }
    // not `ops::call_static`: that would link `create` and `edit`, which write files
    let out = match op {
        "log" => ifcnext_ops::ops::diag::log(req)?,
        "diagnostics" => ifcnext_ops::ops::diag::diagnostics(req)?,
        "validate_check" => ifcnext_ops::ops::validate::check(req)?,
        "convert" => {
            if req.get("formats").and_then(Json::as_bool) != Some(true) {
                return Err(OpError::new(ErrorCode::BadRequest, "convert needs a model here: ifc_convert (Model.convert); without one only {\"formats\": true}"));
            }
            json!({"formats": ifcnext_convert::json::formats_json()})
        }
        _ => {
            let mut v = ifcnext_ops::ops::version();
            v["static_ops"] = serde_json::json!(STATIC_OPS);
            v
        }
    };
    Ok(out.to_string())
}

/// Install the shared logger (ring buffer only; once).
pub fn init_logging() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        ifcnext_ops::log::set_host("wasm");
        ifcnext_ops::log::init();
    });
}

/// Runs a model operation in one reply.
type Run = fn(&ModelObj, &Json) -> Result<Out, OpError>;

/// The rows of the shared table the module answers, picked at compile time:
/// what only the others need (`convert` with its files, the worker threads of
/// the streams) is not linked.
static MODULE_OPS: [Option<(&str, Run)>; MODEL_OPS.len()] = {
    let mut ops: [Option<(&str, Run)>; MODEL_OPS.len()] = [None; MODEL_OPS.len()];
    let mut i = 0;
    while i < ops.len() {
        let op = MODEL_OPS[i];
        if op.in_browser {
            let run: Run = match op.kind {
                OpKind::Reply(run) => run,
                // `elements`, the only stream here: one array instead
                OpKind::Stream(_) => |o, req| elements_array(&o.model, req).map(Out::raw),
            };
            ops[i] = Some((op.name, run));
        }
        i += 1;
    }
    ops
};

/// An open model and what the browser asks of it.
pub struct Doc {
    // `stream` borrows the model in `obj`: it is declared (so dropped) first,
    // and `obj` is boxed so the model never moves while the stream exists
    stream: Option<MeshStream<'static>>,
    /// A stream ran to its end (and was dropped, freeing the kernel's caches).
    streamed: bool,
    obj: Box<ModelObj>,
    psets: Option<FxMap<u64, Vec<u64>>>,
    units: Option<ifcnext::units::Units>,
    /// Element geometry of the clash tests, kept for the next run.
    pub clash_cache: ifcnext_clash::Cache,
}

impl Doc {
    pub fn new(model: Model) -> Doc {
        Doc { stream: None, streamed: false, obj: Box::new(ModelObj { path: String::new(), model }), psets: None, units: None, clash_cache: ifcnext_clash::Cache::with_budget(CLASH_CACHE_TRIANGLES) }
    }
    /// Start streaming geometry chunks (see [`MeshStream::begin`]); replaces a running stream.
    pub fn stream_begin(&mut self, opts: &Json) -> Result<Json, OpError> {
        self.stream = None;
        alloc::reserve_ahead();
        // SAFETY: the model is boxed, never replaced or mutated while the Doc
        // lives, and `stream` is dropped before `obj` (field order) and here
        // before any new stream: the reference never outlives the model
        let model: &'static Model = unsafe { &*(&self.obj.model as *const Model) };
        let (s, info) = MeshStream::begin(model, opts)?;
        self.stream = Some(s);
        self.streamed = false;
        Ok(info)
    }
    /// The next chunk of the running stream: `None` when it is finished (the
    /// stream is then dropped; later calls keep returning `None`).
    pub fn stream_next(&mut self, max_triangles: usize) -> Result<Option<Vec<u8>>, OpError> {
        if self.stream.is_none() && self.streamed {
            return Ok(None);
        }
        let s = self.stream.as_mut().ok_or_else(|| OpError::new(ErrorCode::BadRequest, "no geometry stream: call stream_begin first"))?;
        let chunk = s.next(max_triangles);
        if chunk.is_none() {
            self.stream = None;
            self.streamed = true;
        }
        Ok(chunk)
    }
    /// Convert the model in memory: `{format, types?, where?, tables?, ...}`
    /// as in the `convert` operation, without `output` (the module has no
    /// files). The buffer described in the crate docs.
    pub fn convert(&self, req: &Json) -> Result<Vec<u8>, OpError> {
        if req.get("output").is_some_and(|o| !o.is_null()) {
            return Err(OpError::new(ErrorCode::BadRequest, "\"output\" is not available in the browser: the converted file is returned as bytes"));
        }
        // not `ops::convert::run`: that would link the file output, and with it
        // WASI file imports the page's shim does not have
        let o = ifcnext_ops::ops::convert::options(req)?;
        let (bytes, report) = ifcnext_convert::convert_bytes(&self.obj.model, &o).map_err(ifcnext_ops::ops::convert::op_err)?;
        let json = report.to_json().to_string().into_bytes();
        let mut buf = Vec::with_capacity(4 + json.len() + bytes.len());
        buf.extend_from_slice(&(json.len() as u32).to_le_bytes());
        buf.extend_from_slice(&json);
        buf.extend_from_slice(&bytes);
        Ok(buf)
    }
    pub fn model(&self) -> &Model {
        &self.obj.model
    }
    /// The model without its geometry: `u32 json_len | {"info", "left_out"} |
    /// the IFC file` (see [`Model::without_geometry`]). `info` is the reply of
    /// the `info` operation for the whole model, `left_out` the types missing.
    pub fn light(&self) -> Vec<u8> {
        let m = &self.obj.model;
        let json = json!({"info": ifcnext_ops::ops::model::info(m, &json!({})).unwrap_or_default(), "left_out": m.geometry_types()}).to_string().into_bytes();
        let ifc = m.without_geometry();
        let mut buf = Vec::with_capacity(4 + json.len() + ifc.len());
        buf.extend_from_slice(&(json.len() as u32).to_le_bytes());
        buf.extend_from_slice(&json);
        buf.extend_from_slice(&ifc);
        buf
    }
    /// `{entity, properties, units}`: `units` names the unit of each property
    /// value that has one, by set and name (`{"Qto_WallBaseQuantities": {"Length": "mm"}}`).
    pub fn properties(&mut self, id: u64) -> String {
        let m = &self.obj.model;
        let psets = self.psets.get_or_insert_with(|| meta::pset_index(m));
        let units = self.units.get_or_insert_with(|| ifcnext::units::Units::of(m));
        let p = properties(m, psets, id);
        format!("{},\"units\":{}}}", &p[..p.len() - 1], meta::property_units_json(m, psets, units, id))
    }

    /// `{"fields": [..]}` → `{"project": {"LENGTHUNIT": "mm", ..}, "fields": {"Pset.Prop": "mm", ..}}`:
    /// the project's units, and the unit of each `Pset.Property` field that has one
    /// (null when its values are in several that cannot be converted, such as currencies).
    pub fn units(&mut self, req: &Json) -> Result<String, OpError> {
        let m = &self.obj.model;
        let units = self.units.get_or_insert_with(|| ifcnext::units::Units::of(m));
        let fields = str_list(req, "fields")?.unwrap_or_default();
        let project: serde_json::Map<String, Json> = units.all().map(|(k, v)| (k.to_string(), json!(v))).collect();
        let mut by_field: serde_json::Map<String, Json> = meta::field_units(m, units, &fields).into_iter().map(|(k, v)| (k, json!(v))).collect();
        // values in EUR and USD have no unit in common: null, not the first one's
        for (mixed, _) in meta::mixed_units(m, units, Some(&fields)) {
            by_field.iter_mut().filter(|(f, _)| f.eq_ignore_ascii_case(&mixed)).for_each(|(_, unit)| *unit = Json::Null);
        }
        Ok(json!({"project": project, "fields": by_field}).to_string())
    }
    /// The one-reply operations of the C ABI and HTTP API: `info`, `count`,
    /// `group`, `get`, `tree`; and `elements` (`{types?, where?, select?, limit?}`
    /// → one JSON array of the records, which the browser cannot stream); and
    /// `units` (see [`Doc::units`]).
    pub fn call(&mut self, req: &Json) -> Result<String, OpError> {
        let op = req.get("op").and_then(Json::as_str).ok_or_else(|| OpError::new(ErrorCode::BadRequest, "missing \"op\""))?;
        if op == "clash_prepare" {
            let meshed = ifcnext_clash::prepare(&self.obj.model, &mut self.clash_cache);
            return Ok(serde_json::json!({ "meshed": meshed, "kept": self.clash_cache.len() }).to_string());
        }
        let Some((_, run)) = MODULE_OPS.iter().flatten().find(|(name, _)| *name == op) else {
            return Err(OpError::new(ErrorCode::BadRequest, format!("operation {op:?} is not available here (use info, count, group, get, tree, elements, units, clash, validate or evaluate; convert has its own call, ifc_convert)")));
        };
        if op == "units" {
            return self.units(req);
        }
        if op == "clash" {
            let name = req.get("name").and_then(Json::as_str).unwrap_or("model");
            let tests = ifcnext_ops::ops::clash::tests(req)?;
            let mut report = ifcnext_clash::run_cached(&mut [(name, &self.obj.model, Some(&mut self.clash_cache))], &tests);
            ifcnext_ops::ops::clash::add_hints(&mut report, &[(name, &self.obj.model)], req);
            return Ok(report.to_json().to_string());
        }
        if (op == "validate" || op == "evaluate") && req.get("rules_file").is_some() {
            return Err(OpError::new(ErrorCode::BadRequest, "\"rules_file\" is not available in the browser: send the rules as \"rules\""));
        }
        let out = run(&self.obj, req)?;
        Ok(String::from_utf8_lossy(&out.json).into_owned())
    }
}

/// Triangles of clash geometry a document keeps between runs (about 150
/// bytes each, 600 MB at most): a model of a few million triangles is not
/// meshed again when its tests run again.
const CLASH_CACHE_TRIANGLES: usize = 4_000_000;

/// Clash tests (`{"tests": [..]}`, see `ifcnext_ops::ops::clash`) over
/// `models` (`(name, model)`); the report as JSON.
pub fn clash(models: &[(&str, &Model)], req: &Json) -> Result<String, OpError> {
    ifcnext_ops::ops::clash::run(models, req).map(|j| j.to_string())
}

/// [`clash`] over open documents, each keeping its geometry for the next run.
pub fn clash_docs(docs: &mut [(&str, &mut Doc)], req: &Json) -> Result<String, OpError> {
    let tests = ifcnext_ops::ops::clash::tests(req)?;
    let mut models: Vec<(&str, &Model, Option<&mut ifcnext_clash::Cache>)> = docs.iter_mut().map(|(n, d)| (*n, &d.obj.model, Some(&mut d.clash_cache))).collect();
    // the viewer draws every model in its own coordinates
    let coordinates = ifcnext_ops::ops::clash::coordinates(req, ifcnext_clash::Coordinates::Model)?;
    let mut report = ifcnext_clash::run_cached_in(&mut models, &tests, coordinates);
    let models: Vec<(&str, &Model)> = models.iter().map(|(n, m, _)| (*n, *m)).collect();
    ifcnext_ops::ops::clash::add_hints(&mut report, &models, req);
    Ok(report.to_json().to_string())
}

/// The options JSON of a geometry call: an object, or nothing (or `null`) for the defaults.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
fn mesh_options(bytes: &[u8]) -> Result<Json, OpError> {
    if bytes.is_empty() {
        return Ok(json!({}));
    }
    match serde_json::from_slice(bytes) {
        Ok(Json::Null) => Ok(json!({})),
        Ok(options @ Json::Object(_)) => Ok(options),
        Ok(_) => Err(OpError::new(ErrorCode::BadRequest, "the options must be a JSON object")),
        Err(e) => Err(OpError::new(ErrorCode::BadRequest, format!("the options are not JSON: {e}"))),
    }
}

/// The `models` of a clash request between open models: (handle, name).
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
fn clash_handles(req: &Json) -> Result<Vec<(u32, String)>, OpError> {
    let bad = |message: String| OpError::new(ErrorCode::BadRequest, message);
    let models = req.get("models").and_then(Json::as_array).filter(|a| !a.is_empty()).ok_or_else(|| bad("missing \"models\": a list of {\"handle\", \"name\"}".into()))?;
    let mut list = Vec::with_capacity(models.len());
    for (i, model) in models.iter().enumerate() {
        let handle = model.get("handle").and_then(Json::as_u64).and_then(|h| u32::try_from(h).ok()).ok_or_else(|| bad(format!("models[{i}]: missing \"handle\" (a number)")))?;
        let name = model.get("name").and_then(Json::as_str).unwrap_or("model");
        list.push((handle, name.to_string()));
    }
    Ok(list)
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
        static INDEXERS: RefCell<HashMap<u32, ifcnext::Indexer>> = RefCell::new(HashMap::new());
        static NEXT: Cell<u32> = const { Cell::new(1) };
        static RESULT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    }

    /// Run operation `op`, logged (see `ifcnext_ops::log::traced`).
    fn traced<T>(op: &str, f: impl FnOnce() -> Result<T, OpError>) -> Result<T, OpError> {
        init_logging();
        ifcnext_ops::log::traced(op, f)
    }
    fn set_result(b: Vec<u8>) {
        RESULT.with(|r| *r.borrow_mut() = b);
    }
    fn fail(e: OpError) -> u32 {
        set_result(e.to_json().to_string().into_bytes());
        0
    }
    /// Take back a buffer the host filled after `ifc_alloc`.
    unsafe fn take(ptr: *mut u8, len: usize) -> Vec<u8> {
        if len == 0 {
            return Vec::new();
        }
        Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)).into_vec()
    }
    /// Run `f` on the model of handle `h`. The model is taken out of `DOCS`
    /// while `f` runs and put back after, so no borrow of the map is held
    /// across `f`: a wasm panic does not unwind, it traps, and a borrow held
    /// then would stay held and fail every later call on every model. After
    /// a trap only that model is lost (its handle is then `bad_handle`).
    fn with_doc(h: u32, op: &str, f: impl FnOnce(&mut Doc) -> Result<Vec<u8>, OpError>) -> u32 {
        let Some(mut doc) = DOCS.with(|d| d.borrow_mut().remove(&h)) else {
            return fail(traced::<()>(op, || Err(OpError::new(ErrorCode::BadHandle, "no open model with this handle"))).unwrap_err());
        };
        let r = traced(op, || f(&mut doc));
        DOCS.with(|d| d.borrow_mut().insert(h, doc));
        match r {
            Ok(b) => {
                set_result(b);
                1
            }
            Err(e) => fail(e),
        }
    }

    /// Set up the main thread of the threaded build (`wasm32-wasip1-threads`):
    /// its thread pointer and the constructors, which wasi-libc's reactor
    /// entry would do. Call once, on the main instance only, before anything
    /// else; worker threads start through `wasi_thread_start` instead.
    #[cfg(target_os = "wasi")]
    #[no_mangle]
    pub extern "C" fn ifc_init() {
        extern "C" {
            fn __wasi_init_tp();
            fn __wasm_call_ctors();
        }
        unsafe {
            __wasi_init_tp();
            __wasm_call_ctors();
        }
    }
    /// The time, in milliseconds since 1970-01-01 UTC, for the log records
    /// (the plain module has no clock); the host calls it before its calls.
    #[no_mangle]
    pub extern "C" fn ifc_now(unix_ms: f64) {
        ifcnext_ops::log::set_clock(unix_ms.max(0.0) as u64);
        ifcnext_convert::set_clock(unix_ms.max(0.0) as u64);
    }
    /// Memory for `len` bytes the host writes into, handed back by the next
    /// call; null when memory runs out (a failed allocation would otherwise
    /// trap).
    #[no_mangle]
    pub extern "C" fn ifc_alloc(len: usize) -> *mut u8 {
        if len == 0 {
            return std::ptr::NonNull::dangling().as_ptr();
        }
        let mut v: Vec<u8> = Vec::new();
        if v.try_reserve_exact(len).is_err() {
            return std::ptr::null_mut();
        }
        v.resize(len, 0);
        Box::into_raw(v.into_boxed_slice()) as *mut u8
    }
    /// Resize memory from `ifc_alloc` to `new_len` bytes, keeping the first
    /// `min(len, new_len)`; bytes past `len` are not cleared. For data whose
    /// size is only known at the end (a gzip file unpacked as it arrives): grown
    /// as it comes, then trimmed. Returns the new address (the old one is no
    /// longer valid), or null when memory runs out (the old one still is).
    #[no_mangle]
    pub unsafe extern "C" fn ifc_realloc(ptr: *mut u8, len: usize, new_len: usize) -> *mut u8 {
        use std::alloc::{realloc, Layout};
        if len == 0 {
            return ifc_alloc(new_len);
        }
        if new_len == 0 {
            ifc_free(ptr, len);
            return std::ptr::NonNull::dangling().as_ptr();
        }
        // the layout of the Box<[u8]> that ifc_alloc made
        realloc(ptr, Layout::array::<u8>(len).expect("allocated before"), new_len)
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
        let bytes = take(ptr, len);
        adopt(traced("open", || open(bytes)))
    }
    /// Start indexing a file while its bytes arrive: an indexer handle for
    /// `ifc_index_push` and `ifc_index_open`.
    #[no_mangle]
    pub extern "C" fn ifc_index_begin() -> u32 {
        let h = NEXT.with(|n| {
            let h = n.get();
            n.set(h + 1);
            h
        });
        INDEXERS.with(|x| x.borrow_mut().insert(h, ifcnext::Indexer::new()));
        h
    }
    /// The next bytes of the file, in `ptr[..len]` (read, not taken: they stay
    /// where the host gathers the file).
    #[no_mangle]
    pub unsafe extern "C" fn ifc_index_push(ix: u32, ptr: *const u8, len: usize) {
        if len == 0 {
            return;
        }
        let piece = std::slice::from_raw_parts(ptr, len);
        // out of the map while it works (see `with_doc`)
        if let Some(mut i) = INDEXERS.with(|x| x.borrow_mut().remove(&ix)) {
            i.push(piece);
            INDEXERS.with(|x| x.borrow_mut().insert(ix, i));
        }
    }
    /// Open the whole file in `ptr[..len]` (ownership passes to the model), with
    /// what indexer `ix` found on the way; the indexer is used up. A handle, or 0.
    #[no_mangle]
    pub unsafe extern "C" fn ifc_index_open(ix: u32, ptr: *mut u8, len: usize) -> u32 {
        let buf = take(ptr, len);
        let indexer = INDEXERS.with(|x| x.borrow_mut().remove(&ix));
        adopt(traced("open", || match indexer {
            Some(i) => i.finish(buf).map_err(OpError::from),
            None => open(buf),
        }))
    }
    /// Drop an indexer that will not be opened (the download failed).
    #[no_mangle]
    pub extern "C" fn ifc_index_end(ix: u32) {
        INDEXERS.with(|x| x.borrow_mut().remove(&ix));
    }
    fn adopt(m: Result<Model, OpError>) -> u32 {
        match m {
            Ok(m) => {
                let h = NEXT.with(|n| {
                    let h = n.get();
                    n.set(h + 1);
                    h
                });
                // made before the map is borrowed (see `with_doc`)
                let doc = Doc::new(m);
                DOCS.with(|d| d.borrow_mut().insert(h, doc));
                set_result(Vec::new());
                h
            }
            Err(e) => fail(e),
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
        with_doc(h, "meshes", |d| meshes(d.model(), &mesh_options(&req)?))
    }
    /// Start a geometry stream with the options JSON in `ptr[..len]`: `{"products","offset"}`, or 0.
    #[no_mangle]
    pub unsafe extern "C" fn ifc_stream_begin(h: u32, ptr: *mut u8, len: usize) -> u32 {
        let req = take(ptr, len);
        with_doc(h, "stream_begin", |d| d.stream_begin(&mesh_options(&req)?).map(|j| j.to_string().into_bytes()))
    }
    /// The next chunk buffer (see `stream`), empty when the stream is finished.
    #[no_mangle]
    pub extern "C" fn ifc_stream_next(h: u32, max_triangles: u32) -> u32 {
        with_doc(h, "stream_next", |d| d.stream_next(max_triangles as usize).map(Option::unwrap_or_default))
    }
    /// Stack of each worker thread (the boolean code recurses).
    const THREAD_STACK: usize = 4 << 20;
    /// Size rayon's pool (threaded builds; a no-op otherwise). The number of threads, or 0.
    #[no_mangle]
    pub extern "C" fn ifc_threads(n: u32) -> u32 {
        let n = n.max(1) as usize;
        match rayon::ThreadPoolBuilder::new().num_threads(n).stack_size(THREAD_STACK).build_global() {
            Ok(()) => n as u32,
            Err(_) => rayon::current_num_threads() as u32,
        }
    }
    /// `{"entity","properties"}` JSON of one product (`id` is a STEP id).
    #[no_mangle]
    pub extern "C" fn ifc_properties(h: u32, id: f64) -> u32 {
        with_doc(h, "properties", |d| Ok(d.properties(id as u64).into_bytes()))
    }
    /// The request JSON in `ptr[..len]` (taken), and its operation name.
    unsafe fn request(ptr: *mut u8, len: usize) -> Result<(String, Json), OpError> {
        init_logging();
        let req = take(ptr, len);
        match serde_json::from_slice::<Json>(&req) {
            Ok(v) => Ok((v.get("op").and_then(Json::as_str).unwrap_or("?").to_string(), v)),
            Err(e) => {
                let e = OpError::new(ErrorCode::BadRequest, format!("request is not JSON: {e}"));
                ifcnext_ops::log::op_failed("request", &e);
                Err(e)
            }
        }
    }
    /// Run `{"op": "info" | "count" | "group" | "get" | "tree", ..}` from `ptr[..len]`; JSON reply.
    #[no_mangle]
    pub unsafe extern "C" fn ifc_call(h: u32, ptr: *mut u8, len: usize) -> u32 {
        match request(ptr, len) {
            Ok((op, req)) => with_doc(h, &op, |d| d.call(&req).map(String::into_bytes)),
            Err(e) => fail(e),
        }
    }
    /// Convert a model: the `convert` request JSON in `ptr[..len]`, without
    /// `output`; the buffer of [`Doc::convert`].
    #[no_mangle]
    pub unsafe extern "C" fn ifc_convert(h: u32, ptr: *mut u8, len: usize) -> u32 {
        match request(ptr, len) {
            Ok((_, req)) => with_doc(h, "convert", |d| d.convert(&req)),
            Err(e) => fail(e),
        }
    }
    /// The model without its geometry; the buffer of [`Doc::light`].
    #[no_mangle]
    pub extern "C" fn ifc_light(h: u32) -> u32 {
        with_doc(h, "light", |d| Ok(d.light()))
    }
    /// Clash tests between open models: `{"models": [{"handle", "name"}, ..],
    /// "tests": [..]}` (one model: `ifc_call` with `{"op": "clash"}`); JSON reply.
    #[no_mangle]
    pub unsafe extern "C" fn ifc_clash(ptr: *mut u8, len: usize) -> u32 {
        let req = match request(ptr, len) {
            Ok((_, r)) => r,
            Err(e) => return fail(e),
        };
        let list = match clash_handles(&req) {
            Ok(list) => list,
            Err(e) => return fail(e),
        };
        // the models are taken out of DOCS while the tests run (see `with_doc`)
        let mut taken: Vec<(u32, String, Doc)> = vec![];
        for (h, n) in list {
            match DOCS.with(|d| d.borrow_mut().remove(&h)) {
                Some(doc) => taken.push((h, n, doc)),
                None => {
                    // a handle given twice, or unknown
                    let known = taken.iter().any(|t| t.0 == h);
                    for (h, _, doc) in taken {
                        DOCS.with(|d| d.borrow_mut().insert(h, doc));
                    }
                    let msg = if known { "a model is given twice" } else { "no open model with this handle" };
                    return fail(OpError::new(if known { ErrorCode::BadRequest } else { ErrorCode::BadHandle }, msg));
                }
            }
        }
        let mut docs: Vec<(&str, &mut Doc)> = taken.iter_mut().map(|(_, n, d)| (n.as_str(), d)).collect();
        let r = traced("clash", || clash_docs(&mut docs, &req));
        drop(docs);
        for (h, _, doc) in taken {
            DOCS.with(|d| d.borrow_mut().insert(h, doc));
        }
        match r {
            Ok(s) => {
                set_result(s.into_bytes());
                1
            }
            Err(e) => fail(e),
        }
    }
    /// Run `{"op": "version" | "log" | "diagnostics", ..}` (see [`STATIC_OPS`])
    /// from `ptr[..len]`; JSON reply.
    #[no_mangle]
    pub unsafe extern "C" fn ifc_static(ptr: *mut u8, len: usize) -> u32 {
        let r = request(ptr, len).and_then(|(op, req)| traced(&op, || call_static(&req)));
        match r {
            Ok(s) => {
                set_result(s.into_bytes());
                1
            }
            Err(e) => fail(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ifcnext_ops::Object;

    fn sample() -> Model {
        let p = concat!(env!("CARGO_MANIFEST_DIR"), "/../ifcnext-core/tests/data/wall_opening.ifc");
        open(std::fs::read(p).unwrap()).unwrap()
    }

    fn head(buf: &[u8]) -> (Json, usize) {
        let n = u32::from_le_bytes(buf[..4].try_into().unwrap()) as usize;
        let j: Json = serde_json::from_slice(&buf[4..4 + n]).unwrap();
        (j, align4(buffer::HEAD_LEN_BYTES + n))
    }

    #[test]
    fn mesh_buffer_is_consistent() {
        let m = sample();
        let buf = meshes(&m, &json!({})).unwrap();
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
        let (j, _) = head(&meshes(&m, &json!({"types": ["IfcWall"]})).unwrap());
        let products = j["products"].as_array().unwrap();
        assert!(products.iter().all(|p| p["type"].as_str().unwrap().starts_with("IFCWALL")), "{j}");
        let id = products[0]["id"].as_u64().unwrap();
        let mut d = Doc::new(m);
        let p: Json = serde_json::from_str(&d.properties(id)).unwrap();
        assert_eq!(p["entity"]["id"], id, "{p}");
        let c: Json = serde_json::from_str(&d.call(&json!({"op": "count", "types": ["IfcWall"]})).unwrap()).unwrap();
        assert!(c["count"].as_u64().unwrap() >= 1);
        assert!(d.call(&json!({"op": "entities"})).is_err());
        // elements: one array, with the chosen fields
        let e: Json = serde_json::from_str(&d.call(&json!({"op": "elements", "types": ["IfcWall"], "select": ["id", "type"]})).unwrap()).unwrap();
        let rows = e.as_array().unwrap();
        assert_eq!(rows.len() as u64, c["count"].as_u64().unwrap());
        assert!(rows.iter().all(|r| r["type"].as_str().unwrap().starts_with("IFCWALL") && r["id"].is_u64()), "{e}");
        assert!(d.call(&json!({"op": "elements", "where": ["no operator"]})).is_err());
        // units: the project's, and of the fields asked for
        let u: Json = serde_json::from_str(&d.call(&json!({"op": "units", "fields": ["Qto_WallBaseQuantities.Length", "Pset_WallCommon.FireRating", "name"]})).unwrap()).unwrap();
        assert!(u["project"].is_object() && u["fields"].is_object(), "{u}");
    }

    #[test]
    fn validate_in_the_browser() {
        let mut d = Doc::new(sample());
        let r: Json = serde_json::from_str(&d.call(&json!({"op": "validate", "rules": ["IfcWall: [Name] =~ '^Wall'", "IfcWall: [Tag] is not null"]})).unwrap()).unwrap();
        assert_eq!((r["ok"].as_bool(), r["rules"][0]["status"].as_str(), r["rules"][1]["status"].as_str()), (Some(false), Some("passed"), Some("failed")), "{r}");
        let v: Json = serde_json::from_str(&d.call(&json!({"op": "evaluate", "formula": "len([Name])", "types": "IfcWall"})).unwrap()).unwrap();
        assert_eq!(v["values"][0]["value"], 8);
        assert!(d.call(&json!({"op": "validate", "rules_file": "x.json"})).is_err());
        let c: Json = serde_json::from_str(&call_static(&json!({"op": "validate_check", "formula": "[A] > 1"})).unwrap()).unwrap();
        assert_eq!(c["ok"], true);
    }

    #[test]
    fn convert_in_the_browser() {
        let d = Doc::new(sample());
        let split = |buf: &[u8]| {
            let n = u32::from_le_bytes(buf[..4].try_into().unwrap()) as usize;
            (serde_json::from_slice::<Json>(&buf[4..4 + n]).unwrap(), buf[4 + n..].to_vec())
        };
        let (r, csv) = split(&d.convert(&json!({"format": "csv", "types": ["IfcWall"], "select": ["id", "name"]})).unwrap());
        assert_eq!(String::from_utf8(csv.clone()).unwrap(), "id,name\r\n100,Wall 'A'\r\n");
        assert_eq!(r["format"], "csv");
        assert_eq!(r["bytes"], csv.len());
        let (r, xlsx) = split(&d.convert(&json!({"format": "xlsx"})).unwrap());
        assert_eq!(&xlsx[..2], b"PK", "{r}");
        let (r, glb) = split(&d.convert(&json!({"format": "glb"})).unwrap());
        assert_eq!(&glb[..4], b"glTF");
        assert_eq!(r["geometry"]["products"], 2);
        assert!(d.convert(&json!({"format": "obj"})).is_err(), "two files");
        assert!(d.convert(&json!({"format": "csv", "output": "w.csv"})).is_err(), "no files here");
        let f: Json = serde_json::from_str(&call_static(&json!({"op": "convert", "formats": true})).unwrap()).unwrap();
        assert!(f["formats"].as_array().unwrap().iter().any(|x| x["name"] == "parquet"));
        assert!(call_static(&json!({"op": "convert", "path": "w.ifc"})).is_err());
    }

    #[test]
    fn malformed_requests_are_errors() {
        assert_eq!(mesh_options(b"").unwrap(), json!({}));
        assert_eq!(mesh_options(b"null").unwrap(), json!({}));
        assert_eq!(mesh_options(br#"{"types": "IfcWall"}"#).unwrap(), json!({"types": "IfcWall"}));
        for bad in [&b"{\"types\": "[..], b"[1]", b"5"] {
            assert_eq!(mesh_options(bad).unwrap_err().code, ErrorCode::BadRequest);
        }
        assert_eq!(clash_handles(&json!({"models": [{"handle": 1, "name": "a"}, {"handle": 2}]})).unwrap(), [(1, "a".to_string()), (2, "model".to_string())]);
        // one bad entry is not left out: the report would look complete
        for bad in [json!({}), json!({"models": []}), json!({"models": [{"handle": 1}, {"name": "b"}]}), json!({"models": [{"handle": 4294967297u64}]})] {
            assert_eq!(clash_handles(&bad).unwrap_err().code, ErrorCode::BadRequest, "{bad}");
        }
    }

    #[test]
    fn clash_in_the_browser() {
        let mut d = Doc::new(sample());
        let r: Json = serde_json::from_str(&d.call(&json!({"op": "clash", "name": "demo", "tests": [{"kind": "clearance", "tolerance": 0.01}]})).unwrap()).unwrap();
        assert_eq!(r["models"], json!(["demo"]));
        // the wall stands on the slab: touching, a clearance clash at distance 0
        assert!(r["tests"][0]["count"].as_u64().unwrap() >= 1, "{r}");
        assert!(d.call(&json!({"op": "clash"})).is_err());
        // meshing ahead: the run above kept its elements, nothing is left to mesh
        let p: Json = serde_json::from_str(&d.call(&json!({"op": "clash_prepare"})).unwrap()).unwrap();
        assert_eq!(p["meshed"], 0, "{p}");
        assert!(p["kept"].as_u64().unwrap() >= 2, "{p}");
        let m = sample();
        let two: Json = serde_json::from_str(&clash(&[("a", d.model()), ("b", &m)], &json!({"tests": [{"kind": "duplicate", "ignore": {"same_model": true}}]})).unwrap()).unwrap();
        assert!(two["tests"][0]["count"].as_u64().unwrap() >= 2, "{two}");
    }

    #[test]
    fn static_operations_without_a_model() {
        init_logging();
        let v: Json = serde_json::from_str(&call_static(&json!({"op": "version"})).unwrap()).unwrap();
        assert_eq!(v["abi"], 1);
        let d: Json = serde_json::from_str(&call_static(&json!({"op": "diagnostics", "recent": 5})).unwrap()).unwrap();
        assert!(d["recent"].as_array().unwrap().len() <= 5 && d["target"]["os"].is_string(), "{d}");
        let l: Json = serde_json::from_str(&call_static(&json!({"op": "log"})).unwrap()).unwrap();
        assert_eq!(l["capacity"], 500);
        assert_eq!(call_static(&json!({"op": "info"})).unwrap_err().code, "bad_request");
        assert_eq!(call_static(&json!({"op": "log", "level": "x"})).unwrap_err().code, "bad_request");
    }

    #[test]
    fn lists_may_be_strings_and_nothing_else() {
        let m = sample();
        let (a, _) = head(&meshes(&m, &json!({"types": ["IfcWall"]})).unwrap());
        let (s, _) = head(&meshes(&m, &json!({"types": "IfcWall"})).unwrap());
        assert_eq!(a["products"], s["products"]);
        assert_eq!(meshes(&m, &json!({"types": 5})).unwrap_err().code, "bad_request");
        let mut d = Doc::new(m);
        let all: Json = serde_json::from_str(&d.call(&json!({"op": "count"})).unwrap()).unwrap();
        let walls: Json = serde_json::from_str(&d.call(&json!({"op": "count", "types": "IfcWall"})).unwrap()).unwrap();
        assert!(walls["count"].as_u64() < all["count"].as_u64(), "{walls} {all}");
        assert_eq!(d.call(&json!({"op": "count", "types": {"x": 1}})).unwrap_err().code, "bad_request");
    }

    /// Model operations [`Doc::call`] refuses. Remove an entry when the module gets it.
    /// (`convert` has its own call, [`Doc::convert`].)
    const NOT_IN_MODULE: &[&str] = &["props", "fields", "materials", "entities", "convert"];

    /// The answers are those of the shared operations, as HTTP, MCP and the CLI give them
    /// (`ifcnext-cli/tests/contract.rs`); an operation that is in neither list fails here.
    #[test]
    fn answers_as_the_operations() {
        let mut d = Doc::new(sample());
        let m = ModelObj { path: String::new(), model: sample() };
        for listed in ifcnext_ops::ops::model::OPS {
            let op = listed.trim_end_matches(" (stream)");
            let mut req = json!({
                "op": op, "ids": [100, 99999], "types": ["IfcWall", "IfcSlab"], "by": ["storey"], "formula": "[Name]",
                "fields": ["Qto_WallBaseQuantities.Length"], "rules": [{"id": "R", "types": "IfcWall", "check": "[Tag] is not null"}],
            });
            if op == "clash" {
                req = json!({"op": op, "name": "model", "tests": [{"kind": "hard"}]});
            }
            let got = d.call(&req);
            if NOT_IN_MODULE.contains(&op) {
                assert_eq!(got.unwrap_err().code, "bad_request", "{op}");
                continue;
            }
            let mut got: Json = serde_json::from_str(&got.unwrap_or_else(|e| panic!("{op}: {}", e.message))).unwrap();
            let mut want: Json = match op {
                "elements" => serde_json::from_str(&ifcnext_ops::ops::model::elements_array(&m.model, &req).unwrap()).unwrap(),
                _ => serde_json::from_slice(&m.call(op, &req, &[]).unwrap().json).unwrap(),
            };
            // run times differ from run to run
            for v in [&mut got, &mut want] {
                if let Some(o) = v.as_object_mut() {
                    o.retain(|k, _| k != "ms" && k != "mesh_ms");
                }
                for t in v.get_mut("tests").and_then(Json::as_array_mut).into_iter().flatten() {
                    t.as_object_mut().unwrap().remove("ms");
                }
            }
            assert_eq!(got, want, "{op}");
        }
    }
}
