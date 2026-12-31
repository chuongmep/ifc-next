//! JSON operation protocol over a [`Writer`] (feature `json`). The C ABI
//! (`writer.*` operations, see docs/ABI.md) and the `ifcnext write` command
//! both drive the writer through [`Session::call`], so every host exporter
//! speaks the same small language:
//!
//! | op | request | reply |
//! |---|---|---|
//! | `storey` | `name`, `elevation`, `long_name`?, `guid`?, `key`?, `psets`? | `{"id"}` |
//! | `material` | `name`, `color`?, `category`? | `{"id"}` (same name → same id) |
//! | `type` | `class`, `name`?, `predefined_type`?, `element_type`?, `material`?, `psets`?, `guid`?, `key`? | `{"id"}` |
//! | `mesh` | `vertices`, `triangles`, `float`? + binary, or `positions`/`indices`; `color`? | `{"item"}` |
//! | `extrusion` | `profile`, `depth`, `position`?, `direction`?, `color`? | `{"item"}` |
//! | `element` | `class`, `name`?, `storey`?, `placement`?, `items`?, `mesh`?, `meshes`?, `extrusions`?, `type`?, `material`?, `color`?, `psets`?, `quantities`?, ... | `{"id","guid"}` |
//! | `opening` | `host`, geometry as for `element`, `placement`?, `name`?, `fill`? (element id or element request) | `{"id","fill"?}` |
//! | `pset` | `element`, `name`, `properties` or `quantities` | `{"id"}` |
//! | `wall`, `slab`, `space`, `column`, `beam`, `box` | see [`crate::shapes`] | as `element` |
//! | `finish` | | summary |

pub use crate::keys::unread_sidecar;
use crate::args::{self, optional_number, optional_string};
pub use crate::keys::line_breaks;
use crate::*;
use serde_json::{json, Map, Value as Json};
use std::collections::{HashMap, HashSet};
use std::io::Write;

/// Operations understood by [`Session::call`].
pub const OPS: &[&str] = &[
    "storey", "material", "type", "mesh", "extrusion", "element", "opening", "pset", "wall", "slab", "space", "column", "beam", "box", "status", "finish",
];

fn err<T>(m: impl Into<String>) -> Result<T> {
    Err(Error::refused(m.into()))
}

fn vec3(v: &Json, what: &str) -> Result<[f64; 3]> {
    args::numbers(v, || format!("{what} must be [x,y,z]"), || format!("{what} must contain numbers"))
}

/// Writer options from `writer.new` / sidecar JSON.
pub fn options(v: &Json) -> Result<Options> {
    let mut o = Options::default();
    if let Some(x) = args::optional_str(v, "schema") {
        o.schema = Schema::parse(x).ok_or_else(|| Error::refused(format!("unsupported schema {x:?} (IFC4, IFC2X3 or IFC4X3)")))?;
    }
    if let Some(x) = args::optional_str(v, "units").or_else(|| args::optional_str(v, "length_unit")) {
        o.length_unit = LengthUnit::parse(x).ok_or_else(|| Error::refused(format!("unsupported length unit {x:?} (m, cm, mm, ft, in)")))?;
    }
    let set = |dst: &mut String, k: &str| {
        if let Some(x) = args::optional_str(v, k) {
            *dst = x.to_string();
        }
    };
    set(&mut o.project, "project");
    set(&mut o.site, "site");
    set(&mut o.building, "building");
    set(&mut o.file_name, "file_name");
    set(&mut o.author, "author");
    set(&mut o.organization, "organization");
    set(&mut o.application, "application");
    set(&mut o.application_version, "application_version");
    if let Some(t) = v.get("timestamp").and_then(Json::as_i64) {
        o.timestamp = Some(t);
    }
    o.seed = text_or_number(v, "seed")?;
    o.project_key = text_or_number(v, "project_key")?;
    Ok(o)
}

/// Text argument `k`; a number counts as the text it is written as (`2026` is `"2026"`).
fn text_or_number(v: &Json, k: &str) -> Result<Option<String>> {
    match v.get(k) {
        None | Some(Json::Null) => Ok(None),
        Some(Json::String(s)) => Ok(Some(s.clone())),
        Some(Json::Number(n)) => Ok(Some(n.to_string())),
        Some(x) => err(format!("{k} must be text or a number, not {x}")),
    }
}

/// `[r,g,b]`, `[r,g,b,a]` (0..1) or `"#RRGGBB"` / `"#RRGGBBAA"`.
pub fn color(v: &Json) -> Result<Option<Rgba>> {
    match v {
        Json::Null => Ok(None),
        Json::Array(a) if a.len() == 3 || a.len() == 4 => {
            let mut c = [1.0; 4];
            for (i, x) in a.iter().enumerate() {
                c[i] = x.as_f64().ok_or_else(|| Error::refused("color components must be numbers"))?;
            }
            Ok(Some(c))
        }
        Json::String(h) if h.starts_with('#') && (h.len() == 7 || h.len() == 9) => {
            // only hex digits: a non-ASCII string must not be sliced inside a character
            if !h[1..].bytes().all(|b| b.is_ascii_hexdigit()) {
                return err(format!("bad colour {h:?}"));
            }
            let byte = |i: usize| h.get(i..i + 2).and_then(|x| u8::from_str_radix(x, 16).ok()).map(|b| b as f64 / 255.0).ok_or_else(|| Error::refused(format!("bad colour {h:?}")));
            Ok(Some([byte(1)?, byte(3)?, byte(5)?, if h.len() == 9 { byte(7)? } else { 1.0 }]))
        }
        _ => err(format!("bad colour {v} (use [r,g,b,a] in 0..1 or \"#RRGGBB\")")),
    }
}

/// `{"origin","x_axis","z_axis"}`, `{"matrix":[16]}` or a bare 16-number
/// column-major matrix (rigid only).
pub fn placement(v: &Json) -> Result<Placement> {
    let m = match v {
        Json::Null => return Ok(Placement::default()),
        Json::Array(_) => Some(v),
        Json::Object(o) => o.get("matrix"),
        _ => return err("placement must be an object or a 16-number matrix"),
    };
    if let Some(m) = m {
        let mm: [f64; 16] = args::numbers(m, || "matrix must have 16 numbers (column-major)".into(), || "matrix must contain numbers".into())?;
        return Placement::from_matrix(&mm).ok_or_else(|| Error::refused("placement matrix must be rigid (no scale, shear or mirror): bake it into the mesh"));
    }
    let mut p = Placement::default();
    if let Some(x) = v.get("origin") {
        p.origin = vec3(x, "origin")?;
    }
    if let Some(x) = v.get("x_axis") {
        p.x_axis = vec3(x, "x_axis")?;
    }
    if let Some(x) = v.get("z_axis") {
        p.z_axis = vec3(x, "z_axis")?;
    }
    Ok(p)
}

/// Refuse an object given for a value that has no `value`, or something next to it that
/// would be ignored: a value misspelt `valeu` is not `null`, which removes, and
/// `{"value": 3, "unit": "m"}` in a millimetre project is not 3.
pub fn check_value_object(o: &serde_json::Map<String, Json>, known: &[&str]) -> Result<()> {
    if let Some(k) = o.keys().find(|k| !known.contains(&k.as_str())) {
        let hint = if k.to_ascii_lowercase().starts_with("unit") { ": numbers are in the project's unit" } else { "" };
        return err(format!("{k:?} is not a part of a value ({}){hint}", known.join(", ")));
    }
    if !o.contains_key("value") {
        return err("a value given as an object needs \"value\"");
    }
    Ok(())
}

/// One property value: string, bool, integer, real, or
/// `{"type":"IfcLengthMeasure","value":2.5}`. `null` → `None`.
pub fn prop_value(v: &Json) -> Result<Option<PropValue>> {
    Ok(Some(match v {
        Json::Null => return Ok(None),
        Json::Bool(b) => PropValue::Bool(*b),
        Json::String(x) => PropValue::text(x.as_str()),
        Json::Number(n) => match n.as_i64() {
            Some(i) => PropValue::Integer(i),
            None => PropValue::Real(n.as_f64().unwrap_or(0.0)),
        },
        Json::Array(a) => PropValue::text(a.iter().map(|x| x.as_str().map(str::to_string).unwrap_or_else(|| x.to_string())).collect::<Vec<_>>().join(", ")),
        Json::Object(o) => {
            check_value_object(o, &["type", "value"])?;
            let inner = o.get("value").map(prop_value).transpose()?.flatten();
            let Some(inner) = inner else { return Ok(None) };
            match o.get("type") {
                Some(Json::String(t)) => {
                    let p = PropValue::Typed(t.to_string(), Box::new(inner));
                    // refuse a bad type name now, before anything is written
                    p.to_step()?;
                    p
                }
                None | Some(Json::Null) => inner,
                Some(t) => return err(format!("a value type must be a name such as \"IfcLengthMeasure\", not {t}")),
            }
        }
    }))
}

/// `{"Pset_WallCommon": {"IsExternal": true}}` → property sets.
pub fn psets(v: Option<&Json>) -> Result<Vec<PropertySet>> {
    let Some(v) = v.filter(|v| !v.is_null()) else { return Ok(vec![]) };
    let o = v.as_object().ok_or_else(|| Error::refused("psets must be an object {\"Pset\": {\"Prop\": value}}"))?;
    o.iter().map(|(name, props)| Ok(PropertySet { name: name.clone(), properties: properties(props)? })).collect()
}

/// `{"NominalDiameter": 0.016, "SteelGrade": "B500B"}` → attributes of a class.
fn attributes(v: Option<&Json>) -> Result<Vec<(String, PropValue)>> {
    let Some(v) = v.filter(|v| !v.is_null()) else { return Ok(vec![]) };
    if !v.is_object() {
        return err("attributes must be an object {\"Name\": value}");
    }
    properties(v)
}

/// `{"Prop": value}` → properties (nulls skipped).
pub fn properties(v: &Json) -> Result<Vec<(String, PropValue)>> {
    let o = v.as_object().ok_or_else(|| Error::refused("properties must be an object"))?;
    let mut out = vec![];
    for (k, x) in o {
        if let Some(p) = prop_value(x)? {
            out.push((k.clone(), p));
        }
    }
    Ok(out)
}

/// `{"Qto_WallBaseQuantities": {"Length": 4, "NetVolume": {"type":"volume","value":1.2}}}`.
pub fn quantity_sets(v: Option<&Json>) -> Result<Vec<QuantitySet>> {
    let Some(v) = v.filter(|v| !v.is_null()) else { return Ok(vec![]) };
    let o = v.as_object().ok_or_else(|| Error::refused("quantities must be an object {\"Qto\": {\"Name\": value}}"))?;
    o.iter().map(|(name, q)| Ok(QuantitySet { name: name.clone(), quantities: quantities(q)? })).collect()
}

fn quantities(v: &Json) -> Result<Vec<(String, QuantityKind, f64)>> {
    let o = v.as_object().ok_or_else(|| Error::refused("a quantity set must be an object"))?;
    let mut out = vec![];
    for (k, x) in o {
        let (kind, val) = match x {
            Json::Number(n) => (QuantityKind::guess(k), n.as_f64().unwrap_or(0.0)),
            Json::Object(q) => {
                check_value_object(q, &["type", "value"]).map_err(|e| e.within(format!("quantity {k:?}")))?;
                let kind = match q.get("type").and_then(Json::as_str) {
                    Some(t) => QuantityKind::parse(t).ok_or_else(|| Error::refused(format!("unknown quantity type {t:?}")))?,
                    None => QuantityKind::guess(k),
                };
                (kind, q.get("value").and_then(Json::as_f64).ok_or_else(|| Error::refused(format!("quantity {k:?} needs a numeric value")))?)
            }
            Json::Null => continue,
            _ => return err(format!("quantity {k:?} must be a number or {{\"type\",\"value\"}}")),
        };
        out.push((k.clone(), kind, val));
    }
    Ok(out)
}

/// Extrusion: `{"profile":{"type":"rectangle","x":4,"y":0.2}, "depth":3, "position"?, "direction"?, "color"?}`.
/// Profiles: `rectangle` (x, y; centred), `circle` (radius), `polygon` (points, holes?).
pub fn extrusion(v: &Json) -> Result<Extrusion> {
    let p = args::required(v, "profile", "extrusion needs a profile")?;
    let pts = |x: &Json| -> Result<Vec<[f64; 2]>> {
        let bad = || "polygon points must be [[x,y],...]".to_string();
        // every coordinate must be a number: `[1,"x",2]` is refused, not read as `[1,2]`
        x.as_array().ok_or_else(|| Error::refused(bad()))?.iter().map(|q| args::numbers::<2>(q, bad, bad)).collect()
    };
    let profile = match args::optional_str(p, "type").unwrap_or("").to_ascii_lowercase().as_str() {
        "rectangle" | "rect" => Profile::Rectangle { x: optional_number(p, "x")?.unwrap_or(0.0), y: optional_number(p, "y")?.unwrap_or(0.0) },
        "circle" => Profile::Circle { radius: optional_number(p, "radius")?.unwrap_or(0.0) },
        "polygon" | "polyline" => Profile::Polygon {
            outer: pts(p.get("points").unwrap_or(&Json::Null))?,
            holes: args::list(p, "holes")?.iter().map(pts).collect::<Result<Vec<_>>>()?,
        },
        t => return err(format!("unknown profile type {t:?} (rectangle, circle, polygon)")),
    };
    Ok(Extrusion {
        profile,
        position: placement(v.get("position").unwrap_or(&Json::Null))?,
        direction: v.get("direction").map(|d| vec3(d, "direction")).transpose()?.unwrap_or([0.0, 0.0, 1.0]),
        depth: optional_number(v, "depth")?.ok_or_else(|| Error::refused("extrusion needs a depth"))?,
        color: color(v.get("color").unwrap_or(&Json::Null))?,
    })
}

/// Mesh arrays from inline JSON (`positions`, `indices`) or from the binary
/// buffer: `vertices` × 3 floats (`float`: `f64` default or `f32`, little
/// endian) then `triangles` × 3 `u32`, starting at byte `offset` (default 0).
/// Returns the arrays and the number of binary bytes used.
pub fn mesh_arrays(v: &Json, bin: &[u8]) -> Result<(Vec<f64>, Vec<u32>, usize)> {
    if let Some(p) = v.get("positions") {
        let positions = p.as_array().ok_or_else(|| Error::refused("positions must be an array"))?.iter().map(|x| x.as_f64().ok_or_else(|| Error::refused("positions must be numbers"))).collect::<Result<Vec<_>>>()?;
        let indices = v
            .get("indices")
            .and_then(Json::as_array)
            .ok_or_else(|| Error::refused("indices must be an array"))?
            .iter()
            .map(|x| x.as_u64().filter(|i| *i <= u32::MAX as u64).map(|i| i as u32).ok_or_else(|| Error::refused("indices must be non-negative integers")))
            .collect::<Result<Vec<_>>>()?;
        return Ok((positions, indices, 0));
    }
    let nv = v.get("vertices").and_then(Json::as_u64).ok_or_else(|| Error::refused("mesh needs \"vertices\" and \"triangles\" counts (binary) or \"positions\"/\"indices\" arrays"))? as usize;
    let nt = v.get("triangles").and_then(Json::as_u64).ok_or_else(|| Error::refused("mesh needs a \"triangles\" count"))? as usize;
    let fsize = match args::optional_str(v, "float").unwrap_or("f64") {
        "f64" | "double" => 8,
        "f32" | "float" => 4,
        x => return err(format!("float must be f32 or f64, not {x:?}")),
    };
    let off = v.get("offset").and_then(Json::as_u64).unwrap_or(0) as usize;
    let need = nv.checked_mul(3 * fsize).and_then(|a| nt.checked_mul(12).and_then(|b| a.checked_add(b))).ok_or_else(|| Error::refused("mesh too large"))?;
    if off.checked_add(need).is_none_or(|end| end > bin.len()) {
        return err(format!("binary input has {} bytes, mesh needs {need} from offset {off} ({nv} vertices as {}, {nt} triangles as u32)", bin.len(), if fsize == 8 { "f64" } else { "f32" }));
    }
    let b = &bin[off..off + need];
    let (pb, ib) = b.split_at(nv * 3 * fsize);
    let positions: Vec<f64> = if fsize == 8 {
        pb.chunks_exact(8).map(|c| f64::from_le_bytes(c.try_into().unwrap())).collect()
    } else {
        pb.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap()) as f64).collect()
    };
    let indices: Vec<u32> = ib.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
    Ok((positions, indices, need))
}

/// What a name given to [`Session::name`] stands for: requests name storeys,
/// materials and types (e.g. `"storey": "Level 1"`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameKind {
    /// An `IfcBuildingStorey` (`storey` of element requests).
    Storey,
    /// A material (`material`).
    Material,
    /// A type object (`type`).
    Type,
}

/// The existing geometry items a request names in `items`.
fn item_ids(req: &Json) -> Result<Vec<Id>> {
    match req.get("items") {
        None | Some(Json::Null) => Ok(vec![]),
        Some(Json::Array(a)) => a.iter().map(|x| x.as_u64().ok_or_else(|| Error::refused("items must be ids"))).collect(),
        Some(_) => err("items must be an array of ids"),
    }
}

/// An `opening` request and the element request that fills it, if any.
fn opening_requests(req: &Json) -> Vec<&Json> {
    let mut requests = vec![req];
    requests.extend(req.get("fill").filter(|fill| fill.is_object()));
    requests
}

/// An `element` request with its `openings` and what fills them.
fn element_requests(req: &Json) -> Vec<&Json> {
    let openings = req.get("openings").and_then(Json::as_array).into_iter().flatten();
    let mut requests = vec![req];
    requests.extend(openings.flat_map(opening_requests));
    requests
}

/// New geometry of a request, parsed and checked, not yet written.
enum Geometry {
    Mesh(Vec<f64>, Vec<u32>, Option<Rgba>),
    Extrusion(Extrusion),
}

/// A writer driven by JSON operations, with name lookups for storeys,
/// materials and types.
pub struct Session<W: Write> {
    w: Option<Writer<W>>,
    storeys: HashMap<String, Id>,
    materials: HashMap<String, Id>,
    types: HashMap<String, Id>,
    /// storey id → elevation, for the storey-relative building operations
    elevations: HashMap<Id, f64>,
    last_storey: Option<Id>,
    /// Appending: coordinates are storey-local (every storey at elevation 0).
    local: bool,
    summary: Option<Summary>,
    /// Set when an operation failed after writing part of its entities: the
    /// output is incomplete, so every later operation (and `finish`) fails.
    failed: Option<String>,
}

impl<W: Write> Session<W> {
    /// Start a new file on `out` (see [`Writer::new`]).
    pub fn new(out: W, opts: Options) -> Result<Session<W>> {
        Ok(Session::with_writer(Writer::new(out, opts)?))
    }

    /// A session that appends to an existing file (see [`Writer::append`]).
    /// Coordinates and heights are local to the storey, so every storey
    /// counts as being at elevation 0. Name the file's storeys, materials
    /// and types with [`Session::name`] so that requests can use names.
    pub fn append(out: W, opts: Options, base: &Base) -> Result<Session<W>> {
        Ok(Session { local: true, ..Session::with_writer(Writer::append(out, opts, base)?) })
    }

    fn with_writer(writer: Writer<W>) -> Session<W> {
        Session {
            w: Some(writer),
            storeys: HashMap::new(),
            materials: HashMap::new(),
            types: HashMap::new(),
            elevations: HashMap::new(),
            last_storey: None,
            local: false,
            summary: None,
            failed: None,
        }
    }

    /// Make an object of the file known by name, so that requests can name
    /// it. The first object with a name keeps it.
    pub fn name(&mut self, kind: NameKind, name: &str, id: Id) {
        self.names_mut(kind).entry(name.to_string()).or_insert(id);
    }

    /// Ids by name of one kind.
    pub fn names(&self, kind: NameKind) -> &HashMap<String, Id> {
        match kind {
            NameKind::Storey => &self.storeys,
            NameKind::Material => &self.materials,
            NameKind::Type => &self.types,
        }
    }

    fn names_mut(&mut self, kind: NameKind) -> &mut HashMap<String, Id> {
        match kind {
            NameKind::Storey => &mut self.storeys,
            NameKind::Material => &mut self.materials,
            NameKind::Type => &mut self.types,
        }
    }

    /// The writer, taken out of the session (appending sessions end this way).
    pub fn take_writer(&mut self) -> Option<Writer<W>> {
        self.w.take()
    }

    /// The underlying writer; fails once the session is finished.
    pub fn writer(&mut self) -> Result<&mut Writer<W>> {
        self.w.as_mut().ok_or_else(|| Error::refused("the writer is finished"))
    }

    /// As [`Session::writer`], to read only.
    fn open_writer(&self) -> Result<&Writer<W>> {
        self.w.as_ref().ok_or_else(|| Error::refused("the writer is finished"))
    }

    /// Whether the writer was finished or taken out of the session.
    pub fn is_finished(&self) -> bool {
        self.w.is_none()
    }

    /// Finish once; later calls return the same summary. Fails when an
    /// earlier operation left the output incomplete (see [`Session::failed`]).
    pub fn finish(&mut self) -> Result<Summary> {
        self.check_failed()?;
        if let Some(w) = self.w.take() {
            match w.finish() {
                Ok(s) => self.summary = Some(s),
                Err(e) => {
                    self.failed = Some(format!("finish: {e}"));
                    return Err(e);
                }
            }
        }
        Ok(self.summary.clone().unwrap_or_default())
    }

    /// Why the output is incomplete: an operation failed after it had
    /// written some of its entities (or the output itself failed). `None`
    /// while the output is consistent. A request refused before anything
    /// was written (a bad argument, an unknown storey, a duplicate GlobalId)
    /// does not count: the session goes on.
    pub fn failed(&self) -> Option<&str> {
        self.failed.as_deref()
    }

    /// Mark the output as unusable (e.g. a finished file that could not be
    /// moved into place): `status` reports `why`, and every later operation fails.
    pub fn fail(&mut self, why: String) {
        self.failed.get_or_insert(why);
    }

    fn check_failed(&self) -> Result<()> {
        match &self.failed {
            Some(f) => err(format!("the writer failed earlier ({f}) and its output is incomplete; start a new one")),
            None => Ok(()),
        }
    }

    fn lookup(&self, v: Option<&Json>, map: &HashMap<String, Id>, what: &str) -> Result<Option<Id>> {
        match v {
            None | Some(Json::Null) => Ok(None),
            Some(Json::Number(n)) => n.as_u64().map(Some).ok_or_else(|| Error::refused(format!("{what} id must be a positive integer"))),
            Some(Json::String(name)) => map.get(name).copied().map(Some).ok_or_else(|| Error::refused(format!("unknown {what} {name:?}"))),
            Some(x) => err(format!("{what} must be an id or a name, not {x}")),
        }
    }

    fn pset_target(&mut self, v: Option<&Json>) -> Result<Id> {
        let w = self.open_writer()?;
        match v.and_then(Json::as_str) {
            Some("project") => return Ok(w.project),
            Some("site") => return Ok(w.site),
            Some("building") => return Ok(w.building),
            _ => {}
        }
        self.lookup(v, &self.storeys, "element or storey")?.ok_or_else(|| Error::refused("pset needs \"element\""))
    }

    /// Geometry items from `items`, `mesh`, `meshes` and `extrusions` fields.
    fn items(&mut self, req: &Json, bin: &[u8]) -> Result<Vec<Id>> {
        let mut items = item_ids(req)?;
        let geometry = self.geometry(req, bin)?;
        let w = self.writer()?;
        for g in geometry {
            items.push(match g {
                Geometry::Mesh(p, i, c) => w.add_mesh(&Mesh { positions: &p, indices: &i, color: c })?,
                Geometry::Extrusion(x) => w.add_extrusion(&x)?,
            });
        }
        Ok(items)
    }

    /// The new geometry of the `mesh`, `meshes` and `extrusions` fields,
    /// parsed and checked but not written: a refused item leaves nothing
    /// behind, even when the request has several.
    fn geometry(&self, req: &Json, bin: &[u8]) -> Result<Vec<Geometry>> {
        let w = self.open_writer()?;
        let mut out = vec![];
        let mut meshes: Vec<&Json> = vec![];
        if let Some(m) = req.get("mesh").filter(|m| !m.is_null()) {
            meshes.push(m);
        }
        meshes.extend(args::list(req, "meshes")?);
        if let Some(m) = meshes.iter().find(|m| !m.is_object()) {
            return err(format!("a mesh must be an object ({{\"vertices\",\"triangles\"}} or {{\"positions\",\"indices\"}}), not {m}"));
        }
        let mut cursor = 0usize;
        for m in meshes {
            // consecutive binary meshes follow each other unless an offset is given
            let mut m2 = m.clone();
            if m.get("positions").is_none() && m.get("offset").is_none() {
                m2["offset"] = json!(cursor);
            }
            let (p, i, used) = mesh_arrays(&m2, bin)?;
            cursor = m2.get("offset").and_then(Json::as_u64).unwrap_or(0) as usize + used;
            let c = color(m.get("color").unwrap_or(&Json::Null))?;
            w.check_mesh(&Mesh { positions: &p, indices: &i, color: c })?;
            out.push(Geometry::Mesh(p, i, c));
        }
        let mut ex: Vec<&Json> = vec![];
        if let Some(x) = req.get("extrusion").filter(|x| !x.is_null()) {
            ex.push(x);
        }
        ex.extend(args::list(req, "extrusions")?);
        for x in ex {
            let x = extrusion(x)?;
            w.check_extrusion(&x)?;
            out.push(Geometry::Extrusion(x));
        }
        Ok(out)
    }

    /// Check the GlobalIds `requests` (those of one operation, see
    /// [`element_requests`] and [`opening_requests`]) ask for before anything
    /// is written: each must be valid, new to the file and not repeated.
    fn check_guids(&self, requests: &[&Json]) -> Result<()> {
        let writer = self.open_writer()?;
        let mut seen = HashSet::new();
        for request in requests {
            if let Some(guid) = writer.check_guid(args::optional_str(request, "guid"), args::optional_str(request, "key"))? {
                if !seen.insert(guid.clone()) {
                    return err(format!("duplicate GlobalId {guid:?}: the request gives it twice; GlobalIds must be unique"));
                }
            }
        }
        Ok(())
    }

    /// The [`ElementDef`] of an `element` request, with only its existing
    /// geometry `items` (the new geometry is written once it is accepted).
    fn element_def(&self, req: &Json) -> Result<ElementDef> {
        let storey = self.lookup(req.get("storey"), &self.storeys, "storey")?;
        let type_id = self.lookup(req.get("type"), &self.types, "type")?;
        let material = self.lookup(req.get("material"), &self.materials, "material")?;
        Ok(ElementDef {
            class: optional_string(req, "class").unwrap_or_else(|| "IfcBuildingElementProxy".into()),
            name: optional_string(req, "name"),
            description: optional_string(req, "description"),
            object_type: optional_string(req, "object_type"),
            tag: optional_string(req, "tag"),
            predefined_type: optional_string(req, "predefined_type"),
            long_name: optional_string(req, "long_name"),
            guid: optional_string(req, "guid"),
            key: optional_string(req, "key"),
            storey,
            placement: placement(req.get("placement").unwrap_or(&Json::Null))?,
            items: item_ids(req)?,
            type_id,
            material,
            color: color(req.get("color").unwrap_or(&Json::Null))?,
            overall_height: optional_number(req, "overall_height")?,
            overall_width: optional_number(req, "overall_width")?,
            attributes: attributes(req.get("attributes"))?,
            psets: psets(req.get("psets"))?,
            quantities: quantity_sets(req.get("quantities"))?,
        })
    }

    /// Check an `element` request (its arguments, geometry, openings and
    /// their fills) without writing anything; returns its definition.
    fn check_element(&self, req: &Json, bin: &[u8]) -> Result<ElementDef> {
        let d = self.element_def(req)?;
        let w = self.open_writer()?;
        w.check_element(&d)?;
        self.geometry(req, bin)?;
        if let Some(a) = req.get("openings").filter(|o| !o.is_null()) {
            let a = a.as_array().ok_or_else(|| Error::refused("openings must be an array"))?;
            if schema::is_space(&d.class) && !a.is_empty() {
                return err("a space cannot have openings: only elements such as walls and slabs can");
            }
            for (i, o) in a.iter().enumerate() {
                self.check_opening(None, o).map_err(|e| e.within(format!("openings[{i}]")))?;
            }
        }
        Ok(d)
    }

    /// Check an opening request cut into `host` (`None`: an element not
    /// written yet) and its fill, without writing anything.
    fn check_opening(&self, host: Option<Id>, req: &Json) -> Result<()> {
        if !req.is_object() {
            return err("an opening must be an object");
        }
        let w = self.open_writer()?;
        let pl = placement(req.get("placement").unwrap_or(&Json::Null))?;
        let items = item_ids(req)?;
        let new = self.geometry(req, &[])?;
        if items.is_empty() && new.is_empty() {
            return err("an opening needs geometry (the solid to cut)");
        }
        w.check_opening_parts(host, &items, &pl)?;
        match req.get("fill") {
            None | Some(Json::Null) => Ok(()),
            Some(Json::Number(n)) => match n.as_u64() {
                Some(e) if w.is_element(e) => Ok(()),
                Some(e) => err(format!("#{e} is not an element added to this writer")),
                None => err("fill must be an element id or an element request"),
            },
            Some(f @ Json::Object(_)) => {
                let filling = self.check_element(f, &[])?;
                if schema::is_space(&filling.class) {
                    return err("a space cannot fill an opening: only elements such as doors and windows can");
                }
                Ok(())
            }
            Some(_) => err("fill must be an element id or an element request"),
        }
    }

    /// `element`, plus its `openings` (each cut into it and optionally filled).
    /// The whole request is checked before anything is written, so a refused
    /// one leaves the session usable.
    fn element(&mut self, req: &Json, bin: &[u8]) -> Result<Json> {
        self.check_guids(&element_requests(req))?;
        let mut d = self.check_element(req, bin)?;
        d.items = self.items(req, bin)?;
        let w = self.writer()?;
        let id = w.add_element(&d)?;
        let mut out = json!({"id": id, "guid": w.last_guid()});
        if let Some(a) = req.get("openings").filter(|o| !o.is_null()) {
            let a = a.as_array().ok_or_else(|| Error::refused("openings must be an array"))?;
            let mut res = vec![];
            for (i, o) in a.iter().enumerate() {
                res.push(self.opening(id, o).map_err(|e| e.within(format!("openings[{i}]")))?);
            }
            out["openings"] = Json::Array(res);
        }
        Ok(out)
    }

    /// Cut an opening into `host`; `fill` is an element id or an element request.
    fn opening(&mut self, host: Id, req: &Json) -> Result<Json> {
        self.check_guids(&opening_requests(req))?;
        self.check_opening(Some(host), req)?;
        let placement = placement(req.get("placement").unwrap_or(&Json::Null))?;
        let items = self.items(req, &[])?;
        let d = OpeningDef { name: optional_string(req, "name"), guid: optional_string(req, "guid"), key: optional_string(req, "key"), placement, items };
        let id = self.writer()?.add_opening(host, &d)?;
        let fill = match req.get("fill") {
            None | Some(Json::Null) => Json::Null,
            Some(Json::Number(n)) => {
                let e = n.as_u64().ok_or_else(|| Error::refused("fill must be an element id or an element request"))?;
                self.writer()?.add_fill(id, e)?;
                json!({"id": e})
            }
            Some(f @ Json::Object(_)) => {
                let r = self.element(f, &[])?;
                let e = r["id"].as_u64().unwrap_or_default();
                self.writer()?.add_fill(id, e)?;
                r
            }
            Some(_) => return err("fill must be an element id or an element request"),
        };
        Ok(if fill.is_null() { json!({"id": id}) } else { json!({"id": id, "fill": fill}) })
    }

    /// Run one operation. An operation that fails after writing part of its
    /// entities marks the session as failed (see [`Session::failed`]).
    pub fn call(&mut self, op: &str, req: &Json, bin: &[u8]) -> Result<Json> {
        match op {
            "status" => return Ok(json!({"finished": self.is_finished(), "entities": self.w.as_ref().map(|w| w.entities()), "failed": self.failed})),
            "finish" => return self.finish().map(|s| summary_json(&s)),
            _ => {}
        }
        self.check_failed()?;
        let before = self.w.as_ref().map(|w| w.next_id());
        let res = self.run_op(op, req, bin);
        if res.is_ok() {
            self.warn_all(line_breaks(op, req).into_iter().collect());
            self.warn_all(crate::keys::unread(op, req));
            self.warn_all(crate::shapes::doubtful(op, req));
        }
        if let Err(e) = &res {
            if self.w.as_ref().map(|w| w.next_id()) != before || e.kind == ErrorKind::Io {
                self.failed = Some(format!("{op}: {e}"));
            }
        }
        res
    }

    fn warn_all(&mut self, warnings: Vec<String>) {
        if let Some(w) = &mut self.w {
            warnings.into_iter().for_each(|x| w.warn(x));
        }
    }

    /// Warn, in the summary, of the keys of `req` (`writer.new`, or a whole spec) that
    /// are no options of a file: [`options`] leaves them out.
    pub fn check_options(&mut self, req: &Json) {
        self.warn_all(crate::keys::unread_options(req));
    }

    /// `Level N` for a storey given no name: the next number not in use.
    fn unused_storey_name(&self) -> String {
        let mut number = self.storeys.len() + 1;
        while self.storeys.contains_key(&format!("Level {number}")) {
            number += 1;
        }
        format!("Level {number}")
    }

    /// Run one operation other than `status` and `finish`.
    fn run_op(&mut self, op: &str, req: &Json, bin: &[u8]) -> Result<Json> {
        match op {
            "storey" => self.op_storey(req),
            "material" => self.op_material(req),
            "type" => self.op_type(req),
            "mesh" => self.op_mesh(req, bin),
            "extrusion" => self.op_extrusion(req),
            "element" => self.element(req, bin),
            "opening" => self.op_opening(req),
            "pset" => self.op_pset(req),
            _ if crate::shapes::OPS.contains(&op) => self.op_shape(op, req),
            _ => err(format!("unknown writer operation {op:?}")),
        }
    }

    fn op_storey(&mut self, req: &Json) -> Result<Json> {
        let name = optional_string(req, "name").unwrap_or_else(|| self.unused_storey_name());
        if let Some(&id) = self.storeys.get(&name) {
            return Ok(json!({"id": id, "existing": true}));
        }
        let storey = StoreyDef {
            name: name.clone(),
            elevation: optional_number(req, "elevation")?.unwrap_or(0.0),
            long_name: optional_string(req, "long_name"),
            guid: optional_string(req, "guid"),
            key: optional_string(req, "key"),
            psets: psets(req.get("psets"))?,
        };
        let id = self.writer()?.add_storey(&storey)?;
        self.storeys.insert(name, id);
        if !self.local {
            self.elevations.insert(id, storey.elevation);
        }
        self.last_storey = Some(id);
        Ok(json!({"id": id}))
    }

    fn op_material(&mut self, req: &Json) -> Result<Json> {
        let name = args::required_str(req, "name", "material needs a name")?.to_string();
        if let Some(&id) = self.materials.get(&name) {
            return Ok(json!({"id": id, "existing": true}));
        }
        let color = color(req.get("color").unwrap_or(&Json::Null))?;
        let id = self.writer()?.add_material(&name, color, args::optional_str(req, "category"))?;
        self.materials.insert(name, id);
        Ok(json!({"id": id}))
    }

    fn op_type(&mut self, req: &Json) -> Result<Json> {
        let class = args::required_str(req, "class", "type needs a class")?.to_string();
        let material = self.lookup(req.get("material"), &self.materials, "material")?;
        let type_def = TypeDef {
            class,
            name: optional_string(req, "name"),
            description: optional_string(req, "description"),
            element_type: optional_string(req, "element_type"),
            predefined_type: optional_string(req, "predefined_type"),
            tag: optional_string(req, "tag"),
            attributes: attributes(req.get("attributes"))?,
            guid: optional_string(req, "guid"),
            key: optional_string(req, "key"),
            material,
            psets: psets(req.get("psets"))?,
        };
        let id = self.writer()?.add_type(&type_def)?;
        if let Some(name) = type_def.name {
            self.types.insert(name, id);
        }
        Ok(json!({"id": id}))
    }

    fn op_mesh(&mut self, req: &Json, bin: &[u8]) -> Result<Json> {
        let (positions, indices, _) = mesh_arrays(req, bin)?;
        let color = color(req.get("color").unwrap_or(&Json::Null))?;
        let id = self.writer()?.add_mesh(&Mesh { positions: &positions, indices: &indices, color })?;
        Ok(json!({"item": id}))
    }

    fn op_extrusion(&mut self, req: &Json) -> Result<Json> {
        let extrusion = extrusion(req)?;
        Ok(json!({"item": self.writer()?.add_extrusion(&extrusion)?}))
    }

    fn op_opening(&mut self, req: &Json) -> Result<Json> {
        let host = req.get("host").and_then(Json::as_u64).ok_or_else(|| Error::refused("opening needs \"host\" (the element id)"))?;
        self.opening(host, req)
    }

    fn op_pset(&mut self, req: &Json) -> Result<Json> {
        let target = self.pset_target(req.get("element"))?;
        let name = args::required_str(req, "name", "pset needs a name")?.to_string();
        let id = if let Some(values) = req.get("quantities") {
            let set = QuantitySet { name, quantities: quantities(values)? };
            self.writer()?.add_quantities(target, &set)?
        } else {
            let set = PropertySet { name, properties: properties(req.get("properties").unwrap_or(&Json::Object(Map::new())))? };
            self.writer()?.add_pset(target, &set)?
        };
        Ok(json!({"id": id}))
    }

    /// A building operation (`wall`, `slab`, ...) on its storey: the one
    /// named, or else the last one added.
    fn op_shape(&mut self, op: &str, req: &Json) -> Result<Json> {
        let mut req = req.clone();
        let storey = self.lookup(req.get("storey"), &self.storeys, "storey")?.or(self.last_storey);
        if let (Some(id), Some(fields)) = (storey, req.as_object_mut()) {
            fields.insert("storey".into(), json!(id));
        }
        let elevation = storey.and_then(|id| self.elevations.get(&id).copied()).unwrap_or(0.0);
        let unit = self.writer()?.options().length_unit.metres();
        let element = crate::shapes::expand(op, &req, elevation, unit)?;
        self.element(&element, &[])
    }
}

/// Write a whole file from one JSON spec: writer options (`schema`, `units`,
/// `project`, ...) plus `ops`, a list of operation requests (`{"op":"wall",...}`).
/// Returns `{"summary", "results"}` (one reply per op). An error names the op:
/// `ops[3] (wall): ...`; the output is then incomplete.
pub fn build<W: Write>(out: W, spec: &Json) -> Result<Json> {
    if !spec.is_object() {
        return err("the spec must be a JSON object with \"ops\"");
    }
    let ops = spec.get("ops").and_then(Json::as_array).ok_or_else(|| Error::refused("the spec needs \"ops\": [{\"op\": \"storey\", ...}, ...]"))?;
    let mut s = Session::new(out, options(spec)?)?;
    s.check_options(spec);
    let mut results = Vec::with_capacity(ops.len());
    for (i, o) in ops.iter().enumerate() {
        let op = o.get("op").and_then(Json::as_str).ok_or_else(|| Error::refused(format!("ops[{i}] has no \"op\"")))?;
        if op == "finish" {
            if i + 1 != ops.len() {
                return err(format!("ops[{i}]: finish must be the last operation"));
            }
            break;
        }
        results.push(s.call(op, o, &[]).map_err(|e| e.within(format!("ops[{i}] ({op})")))?);
    }
    let summary = s.finish()?;
    Ok(json!({"summary": summary_json(&summary), "results": results}))
}

/// A [`Summary`] as a JSON object with the same field names.
pub fn summary_json(s: &Summary) -> Json {
    json!({
        "entities": s.entities, "elements": s.elements, "spaces": s.spaces, "storeys": s.storeys,
        "types": s.types, "materials": s.materials, "items": s.items, "triangles": s.triangles,
        "psets": s.psets, "openings": s.openings, "warnings": s.warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_ops() {
        let mut buf = Vec::new();
        {
            let o = options(&json!({"schema":"IFC4","units":"mm","project":"P","seed":"s","timestamp":0})).unwrap();
            assert_eq!(o.length_unit, LengthUnit::Millimetre);
            let mut s = Session::new(&mut buf, o).unwrap();
            let l = s.call("storey", &json!({"name":"L1","elevation":0}), &[]).unwrap()["id"].as_u64().unwrap();
            assert_eq!(s.call("storey", &json!({"name":"L1"}), &[]).unwrap()["id"], l);
            s.call("material", &json!({"name":"Brick","color":"#C04020"}), &[]).unwrap();
            s.call("type", &json!({"class":"IfcWall","name":"WT","material":"Brick","psets":{"Pset_WallCommon":{"LoadBearing":false}}}), &[]).unwrap();
            // binary mesh: 3 vertices f32 + 1 triangle
            let mut bin = vec![];
            for v in [0f32, 0., 0., 1000., 0., 0., 0., 1000., 0.] {
                bin.extend_from_slice(&v.to_le_bytes());
            }
            for i in [0u32, 1, 2] {
                bin.extend_from_slice(&i.to_le_bytes());
            }
            let r = s
                .call(
                    "element",
                    &json!({"class":"IfcWall","name":"W","storey":"L1","type":"WT","material":"Brick","key":"x",
                            "mesh":{"vertices":3,"triangles":1,"float":"f32"},
                            "extrusions":[{"profile":{"type":"circle","radius":50},"depth":100}],
                            "psets":{"Custom":{"Note":"hi","N":3,"R":1.5,"L":{"type":"IfcLengthMeasure","value":2}}},
                            "quantities":{"Qto":{"Length":4000,"NetArea":{"type":"area","value":2}}}}),
                    &bin,
                )
                .unwrap();
            assert_eq!(r["guid"], guid::from_key("x"));
            let id = r["id"].as_u64().unwrap();
            assert!(s.call("element", &json!({"mesh":{"vertices":3,"triangles":1}}), &bin).is_err(), "f64 needs more bytes");
            assert!(s.call("element", &json!({"storey":"nope"}), &[]).is_err());
            assert!(s.call("pset", &json!({"element": id, "name":"Later","properties":{"A":true}}), &[]).unwrap()["id"].is_u64());
            assert!(s.call("pset", &json!({"element": "building", "name":"B","quantities":{"Height":3}}), &[]).is_ok());
            assert!(s.call("pset", &json!({"element": 999999, "name":"x","properties":{"A":1}}), &[]).is_err());
            let sum = s.call("finish", &json!({}), &[]).unwrap();
            assert_eq!(sum["elements"], 1);
            assert_eq!(sum["items"], 2);
            assert!(s.call("storey", &json!({}), &[]).is_err());
            assert_eq!(s.call("finish", &json!({}), &[]).unwrap(), sum);
        }
        let t = String::from_utf8(buf).unwrap();
        assert!(t.contains("IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.)"));
        assert!(t.contains("IFCCOLOURRGB($,0.7529411764705882,0.25098039215686274,0.12549019607843137)"));
        assert!(t.contains("IFCPROPERTYSINGLEVALUE('LoadBearing',$,IFCBOOLEAN(.F.),$)"));
        assert!(t.contains("IFCLENGTHMEASURE(2.)"));
        assert!(t.contains("IFCQUANTITYAREA('NetArea',$,$,2.,$)"));
        // an extrusion next to a mesh
        assert!(t.contains("'Body','SurfaceOrSolidModel'"));
    }

    /// GlobalIds of every rooted entity (`#n=IFCX('22 chars',...`).
    fn guids(text: &str) -> Vec<String> {
        text.lines().filter_map(|l| l.split_once("('").map(|x| x.1)).filter(|r| r.len() > 23 && r.as_bytes()[22] == b'\'').map(|r| r[..22].to_string()).collect()
    }

    #[test]
    fn global_ids_are_unique() {
        let mut buf = Vec::new();
        {
            let mut s = Session::new(&mut buf, options(&json!({"seed":"s","timestamp":0})).unwrap()).unwrap();
            s.call("storey", &json!({"name":"L1","key":"st"}), &[]).unwrap();
            let ext = json!([{"profile":{"type":"rectangle","x":1,"y":1},"depth":1}]);
            let a = s.call("element", &json!({"class":"IfcWall","key":"a","extrusions":ext}), &[]).unwrap();
            let dup = |r: Result<Json>| r.unwrap_err().message.contains("duplicate GlobalId");
            assert!(dup(s.call("element", &json!({"class":"IfcWall","key":"a","extrusions":ext}), &[])), "same key");
            assert!(dup(s.call("element", &json!({"class":"IfcSlab","guid":a["guid"],"extrusions":ext}), &[])), "same guid");
            assert!(dup(s.call("type", &json!({"class":"IfcWall","name":"T","key":"a"}), &[])));
            assert!(dup(s.call("storey", &json!({"name":"L2","key":"st"}), &[])));
            let o = json!({"offset":1,"width":0.9,"height":2,"fill":{"key":"f"}});
            assert!(dup(s.call("wall", &json!({"start":[0,0],"end":[5,0],"thickness":0.2,"height":3,"openings":[o, o]}), &[])), "twice in one request");
            assert!(dup(s.call("wall", &json!({"start":[0,0],"end":[5,0],"thickness":0.2,"height":3,"openings":[{"offset":1,"width":0.9,"height":2,"fill":{"key":"a"}}]}), &[])), "a fill");
            // refused before anything was written: the session goes on
            assert_eq!(s.failed(), None);
            s.call("wall", &json!({"start":[0,0],"end":[5,0],"thickness":0.2,"height":3,"key":"w","openings":[o]}), &[]).unwrap();
            s.call("finish", &json!({}), &[]).unwrap();
        }
        let all = guids(&String::from_utf8(buf).unwrap());
        assert!(all.len() > 10);
        let unique: HashSet<&String> = all.iter().collect();
        assert_eq!(unique.len(), all.len(), "{all:?}");
    }

    #[test]
    fn a_failure_after_writing_poisons_the_session() {
        let mut buf = Vec::new();
        let mut s = Session::new(&mut buf, options(&json!({})).unwrap()).unwrap();
        let ext = json!([{"profile":{"type":"rectangle","x":1,"y":1},"depth":1}]);
        // a bad request that writes nothing is only refused
        assert!(s.call("wall", &json!({"start":[0,0],"end":[0,0],"thickness":0.2,"height":3}), &[]).is_err());
        assert_eq!(s.failed(), None);
        // a bad opening is found before the wall is written
        let e = s.call("element", &json!({"class":"IfcWall","extrusions":ext,"openings":[{"placement":"bad"}]}), &[]).unwrap_err();
        assert!(e.message.contains("placement"), "{e:?}");
        assert_eq!(s.failed(), None);
        // the wall and its opening are written before the opening of the
        // filling door is found to reuse the opening's key
        let door = json!({"class":"IfcDoor","extrusions":ext,"openings":[{"extrusions":ext,"key":"K"}]});
        let e = s.call("element", &json!({"class":"IfcWall","extrusions":ext,"openings":[{"extrusions":ext,"key":"K","fill":door}]}), &[]).unwrap_err();
        assert!(e.message.contains("duplicate GlobalId"), "{e:?}");
        assert!(s.failed().unwrap().starts_with("element: "));
        assert!(s.call("storey", &json!({"name":"L1"}), &[]).unwrap_err().message.contains("failed earlier"));
        assert!(s.call("finish", &json!({}), &[]).unwrap_err().message.contains("incomplete"));
        assert!(s.finish().is_err());
        let st = s.call("status", &json!({}), &[]).unwrap();
        assert!(st["failed"].is_string(), "{st}");
    }

    #[test]
    fn every_listed_op_is_handled() {
        for op in crate::shapes::OPS {
            assert!(OPS.contains(op), "{op} is a building operation but not in OPS");
        }
        let mut s = Session::new(Vec::new(), options(&json!({})).unwrap()).unwrap();
        for op in OPS {
            if let Err(e) = s.call(op, &json!({}), &[]) {
                assert!(!e.message.contains("unknown"), "{op}: {e:?}");
            }
        }
    }

    #[test]
    fn parsing_helpers() {
        assert_eq!(color(&json!([1, 0, 0])).unwrap(), Some([1.0, 0.0, 0.0, 1.0]));
        assert!(color(&json!("red")).is_err());
        let p = placement(&json!({"origin":[1,2,3]})).unwrap();
        assert_eq!(p.origin, [1.0, 2.0, 3.0]);
        assert!(placement(&json!([2, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1])).is_err());
        assert_eq!(prop_value(&json!(null)).unwrap(), None);
        assert_eq!(prop_value(&json!(["a", 1])).unwrap(), Some(PropValue::Label("a, 1".into())));
        assert!(extrusion(&json!({"profile":{"type":"hexagon"},"depth":1})).is_err());
        let e = extrusion(&json!({"profile":{"type":"polygon","points":[[0,0],[1,0],[0,1]],"holes":[]},"depth":2})).unwrap();
        assert_eq!(e.depth, 2.0);
        assert!(options(&json!({"schema":"IFC5"})).is_err());
    }
}
