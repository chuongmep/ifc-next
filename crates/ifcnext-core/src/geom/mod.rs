//! Geometry kernel: IFC products → triangle meshes.
//!
//! All geometry is computed in model length units and in the product's
//! object coordinate system (numerically stable even for georeferenced
//! models far from the origin); [`Shape::placement`] positions it and
//! [`Kernel::length_unit`] converts to metres at export time.

mod boxcut;
mod csg;
mod curve;
mod profile;
mod solid;
pub(crate) mod tol;

pub use csg::{boolean, repair, trim, Op};
pub use profile::Profile;
pub use solid::{extrude, loft, sweep};

use crate::math::{frame, v3, Tf, V3};
use crate::mesh::Mesh;
use crate::{bail, FxMap, Model, Result, Value};
use rayon::prelude::*;
use std::f64::consts::PI;
use std::borrow::Cow;
use std::sync::{Arc, OnceLock, RwLock};

/// RGBA colour, components in 0..1.
pub type Rgba = [f32; 4];

/// Conversion options.
#[derive(Clone, Debug)]
pub struct Settings {
    /// Segments used to discretise a full circle.
    pub segments: usize,
    /// Subtract `IfcOpeningElement`s from their host elements.
    pub openings: bool,
    /// Only these entity types (upper or mixed case). Empty = all products.
    pub include: Vec<String>,
    /// Skip these entity types.
    pub exclude: Vec<String>,
    /// Weld vertices and drop degenerate triangles.
    pub weld: bool,
    /// Share the geometry of a mapped representation (IfcRepresentationMap)
    /// that at least this many IfcMappedItems place: its parts come out as
    /// [`Part::instance`] instead of a copied mesh. 0 (the default) never shares.
    pub instancing: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            segments: 24,
            openings: true,
            include: vec![],
            exclude: vec!["IFCOPENINGELEMENT".into(), "IFCSPACE".into()],
            weld: true,
            instancing: 0,
        }
    }
}

/// A piece of a shape with a single colour.
#[derive(Clone, Debug, Default)]
pub struct Part {
    /// Triangles of this part, in object coordinates (model units). Empty
    /// when the part is an [`instance`](Part::instance).
    pub mesh: Mesh,
    /// Style colour, or `None` to use the entity type's [`default_color`].
    pub color: Option<Rgba>,
    /// Geometry shared with other products (see [`Settings::instancing`]).
    pub instance: Option<Instance>,
}

/// A part drawn from a shared mesh: the mesh of a mapped representation,
/// built once, placed by `transform`.
#[derive(Clone, Debug)]
pub struct Instance {
    /// Same key, same `mesh`: lets a renderer upload it once.
    pub key: u64,
    /// The shared triangles, in the mapped representation's coordinates.
    pub mesh: Arc<Mesh>,
    /// Shared coordinates to the product's object coordinates.
    pub transform: Tf,
}

impl Part {
    /// The part's triangles in object coordinates (an instance is placed here).
    pub fn resolved(&self) -> Cow<'_, Mesh> {
        match &self.instance {
            Some(i) => Cow::Owned(i.mesh.as_ref().clone().transformed(&i.transform)),
            None => Cow::Borrowed(&self.mesh),
        }
    }
    /// Number of triangles, shared ones included.
    pub fn triangle_count(&self) -> usize {
        self.instance.as_ref().map_or(self.mesh.tri.len(), |i| i.mesh.tri.len())
    }
    /// Whether the part has no triangles.
    pub fn is_empty(&self) -> bool {
        self.triangle_count() == 0
    }
    /// The same part with its own copy of the triangles (no `instance`).
    pub fn materialized(self) -> Part {
        match self.instance {
            Some(ref i) => Part { mesh: i.mesh.as_ref().clone().transformed(&i.transform), color: self.color, instance: None },
            None => self,
        }
    }
}

/// Tessellated product.
#[derive(Clone, Debug)]
pub struct Shape {
    /// STEP id (`#id`) of the product.
    pub id: u64,
    /// GlobalId of the product (empty when it has none).
    pub guid: String,
    /// Upper-case entity type, e.g. `IFCWALL`.
    pub ty: String,
    /// Name attribute of the product (empty when unset).
    pub name: String,
    /// Object placement (model units).
    pub placement: Tf,
    /// Geometry in object coordinates (model units).
    pub parts: Vec<Part>,
    /// Non-fatal problems met while building the shape.
    pub warnings: Vec<String>,
}

impl Shape {
    /// Total number of triangles over all parts.
    pub fn triangle_count(&self) -> usize {
        self.parts.iter().map(Part::triangle_count).sum()
    }
    /// Product geometry merged into one mesh in world coordinates.
    pub fn world_mesh(&self, scale: f64) -> Mesh {
        let tf = Tf::scale(scale).mul(&self.placement);
        let mut m = Mesh::default();
        for p in &self.parts {
            m.append(&p.resolved());
        }
        m.transformed(&tf)
    }
}

/// Default colours per entity type (used when no style is assigned).
pub fn default_color(ty: &str) -> Rgba {
    match ty {
        "IFCWALL" | "IFCWALLSTANDARDCASE" | "IFCWALLELEMENTEDCASE" => [0.8, 0.8, 0.8, 1.0],
        "IFCSLAB" | "IFCSLABSTANDARDCASE" | "IFCSLABELEMENTEDCASE" | "IFCCOVERING" => [0.4, 0.4, 0.4, 1.0],
        "IFCWINDOW" | "IFCWINDOWSTANDARDCASE" => [0.75, 0.8, 0.75, 0.3],
        "IFCDOOR" | "IFCDOORSTANDARDCASE" => [0.55, 0.3, 0.15, 1.0],
        "IFCROOF" => [0.24, 0.08, 0.04, 1.0],
        "IFCSPACE" => [0.6, 0.6, 0.6, 0.2],
        "IFCOPENINGELEMENT" => [0.2, 0.2, 0.9, 0.3],
        "IFCBEAM" | "IFCCOLUMN" | "IFCMEMBER" | "IFCBEAMSTANDARDCASE" | "IFCCOLUMNSTANDARDCASE" | "IFCMEMBERSTANDARDCASE" => {
            [0.6, 0.6, 0.65, 1.0]
        }
        "IFCSTAIR" | "IFCSTAIRFLIGHT" | "IFCRAMP" | "IFCRAMPFLIGHT" | "IFCRAILING" => [0.75, 0.7, 0.6, 1.0],
        "IFCFURNISHINGELEMENT" | "IFCFURNITURE" => [0.75, 0.6, 0.4, 1.0],
        "IFCSITE" | "IFCGEOGRAPHICELEMENT" => [0.75, 0.8, 0.65, 1.0],
        "IFCPLATE" | "IFCCURTAINWALL" => [0.7, 0.75, 0.8, 0.5],
        _ => [0.7, 0.7, 0.7, 1.0],
    }
}

fn si_prefix(p: Option<&str>) -> f64 {
    match p.unwrap_or("") {
        "EXA" => 1e18,
        "PETA" => 1e15,
        "TERA" => 1e12,
        "GIGA" => 1e9,
        "MEGA" => 1e6,
        "KILO" => 1e3,
        "HECTO" => 1e2,
        "DECA" => 1e1,
        "DECI" => 1e-1,
        "CENTI" => 1e-2,
        "MILLI" => 1e-3,
        "MICRO" => 1e-6,
        "NANO" => 1e-9,
        "PICO" => 1e-12,
        "FEMTO" => 1e-15,
        "ATTO" => 1e-18,
        _ => 1.0,
    }
}

/// Geometry kernel over a model: units, placements, styles and openings are read once in [`Kernel::new`], shapes are built on demand.
pub struct Kernel<'m> {
    /// The model being converted.
    pub model: &'m Model,
    /// Conversion options.
    pub settings: Settings,
    /// Metres per model length unit.
    pub length_unit: f64,
    /// Radians per model plane-angle unit.
    pub angle_unit: f64,
    /// Geometric tolerance in model units.
    pub eps: f64,
    placements: Placements,
    styles: FxMap<u64, Rgba>,
    product_colors: FxMap<u64, Rgba>,
    openings: FxMap<u64, Vec<u64>>,
    map_cache: RwLock<FxMap<u64, Arc<MappedRep>>>,
    /// Mapped representations shared as [`Instance`]s (see [`Settings::instancing`]).
    shared_reps: crate::FxSet<u64>,
}

/// World transforms of all object placements, read once by [`Kernel::new`].
#[derive(Default)]
struct Placements {
    tf: FxMap<u64, Tf>,
    /// Placements that fell back to identity (unsupported, like
    /// IfcGridPlacement, or broken), or that sit on one that did; reported
    /// as a warning of the products placed by them.
    issues: FxMap<u64, String>,
}

/// A mapped representation (IfcRepresentationMap), tessellated once and
/// shared by all the mapped items that place it.
struct MappedRep {
    parts: Vec<Part>,
    /// Triangles over all parts.
    triangles: usize,
    /// It went past [`TRIANGLES_MAX`]: `parts` is empty and every use fails.
    over_budget: bool,
    /// Problems met while building it, repeated for every product using it.
    warnings: Vec<String>,
    /// The parts' meshes cleaned up once, for the products that place the
    /// representation as it is (see [`Kernel::item`]).
    shared: OnceLock<Vec<Arc<Mesh>>>,
}

/// A part while its product is being built.
struct WorkPart {
    part: Part,
    /// Touched by an opening: boolean output needs [`repair`], not welding.
    cut: bool,
    /// Whether the welded mesh was closed, decided by the first opening that
    /// reaches it (an open surface is trimmed instead of subtracted from).
    closed: Option<bool>,
}

/// Entities per parallel piece of the kernel's preparation.
const PREP_CHUNK: usize = 4096;

/// Parts per shared representation (instance keys keep the part index in 16 bits).
const SHARED_PARTS_MAX: usize = 1 << 16;

/// Triangles one product, one mapped representation or one solid may have
/// (about 16.8 million, several hundred MB of mesh). Far beyond real products,
/// it stops a few lines of nested mapped items, each placing the level
/// below several times, from multiplying a mesh without bound.
pub const TRIANGLES_MAX: usize = 1 << 24;

/// Points the curves and profiles of one representation item may produce,
/// nested segments and repeated uses counted each time (about 4.2 million).
/// It stops nested composite curves and composite profiles that use the
/// level below several times from growing without bound.
pub const POINTS_MAX: usize = 1 << 22;

/// Warnings kept per product: a broken mapped representation repeats its
/// warnings for every use, and nested uses would multiply them.
pub const WARNINGS_MAX: usize = 1000;

/// State of one representation item's evaluation: sub-results memoised by
/// entity id (an operand, curve or profile used twice is built once; they do
/// not depend on where they are used) and the points produced so far.
#[derive(Default)]
pub(crate) struct Cx {
    solids: FxMap<u64, (Mesh, solid::PostProcess)>,
    curves: FxMap<u64, Vec<V3>>,
    profiles: FxMap<u64, Vec<Profile>>,
    points: usize,
}

impl Cx {
    /// Count `n` more curve or profile points: an error past [`POINTS_MAX`].
    pub(crate) fn add_points(&mut self, n: usize) -> Result<()> {
        self.points = self.points.saturating_add(n);
        if self.points > POINTS_MAX {
            log::warn!(target: "ifcnext::geom", "curves and profiles of a representation item exceed POINTS_MAX ({POINTS_MAX} points): the item fails");
            bail!("curves and profiles exceed the limit of {POINTS_MAX} points");
        }
        Ok(())
    }
}

/// Triangles a product (or a mapped representation) may still take, see
/// [`TRIANGLES_MAX`].
struct Budget {
    room: usize,
    /// Set once the budget is exceeded: the whole representation fails
    /// instead of losing the offending item with a warning.
    exceeded: bool,
    /// Set once a mapped representation is found to map itself (through
    /// any chain of maps): like `exceeded`, the whole representation fails.
    cyclic: bool,
    /// The mapped representations being built around this one, outermost first.
    maps: Vec<u64>,
}

impl Budget {
    fn new() -> Budget {
        Budget { room: TRIANGLES_MAX, exceeded: false, cyclic: false, maps: vec![] }
    }

    /// Whether an item failing must fail the whole representation.
    fn fatal(&self) -> bool {
        self.exceeded || self.cyclic
    }

    /// Take `n` triangles, or fail and mark the budget exceeded.
    fn take(&mut self, n: usize) -> Result<()> {
        if n > self.room {
            return Err(self.exceed());
        }
        self.room -= n;
        Ok(())
    }

    fn exceed(&mut self) -> crate::Error {
        if !self.exceeded {
            log::warn!(target: "ifcnext::geom", "geometry exceeds TRIANGLES_MAX ({TRIANGLES_MAX} triangles): the representation fails");
        }
        self.exceeded = true;
        crate::Error(format!("geometry exceeds the limit of {TRIANGLES_MAX} triangles"))
    }
}

/// Append `more` to `warnings`, keeping at most [`WARNINGS_MAX`] of them
/// (plus one note that the rest were dropped).
fn extend_warnings(warnings: &mut Vec<String>, more: &[String]) {
    let room = WARNINGS_MAX.saturating_sub(warnings.len());
    if more.len() <= room {
        warnings.extend_from_slice(more);
        return;
    }
    warnings.extend_from_slice(&more[..room]);
    if warnings.len() == WARNINGS_MAX {
        log::warn!(target: "ifcnext::geom", "more than WARNINGS_MAX ({WARNINGS_MAX}) warnings for one product: the rest are dropped");
        warnings.push(format!("more than {WARNINGS_MAX} warnings; the rest are not reported"));
    }
}

/// Small accessor helpers over decoded argument lists.
pub(crate) trait ArgsExt<'a> {
    fn f(&self, i: usize) -> Result<f64>;
    fn fo(&self, i: usize) -> Option<f64>;
    fn r(&self, i: usize) -> Result<u64>;
    fn ro(&self, i: usize) -> Option<u64>;
    fn at(&self, i: usize) -> &Value<'a>;
}
const NULL: Value<'static> = Value::Null;
impl<'a> ArgsExt<'a> for [Value<'a>] {
    fn f(&self, i: usize) -> Result<f64> {
        match self.get(i).and_then(|v| v.as_f64()) {
            Some(x) if x.is_finite() => Ok(x),
            _ => bail!("expected number at argument {i}"),
        }
    }
    fn fo(&self, i: usize) -> Option<f64> {
        self.get(i).and_then(|v| v.as_f64()).filter(|x| x.is_finite())
    }
    fn r(&self, i: usize) -> Result<u64> {
        match self.get(i).and_then(|v| v.as_ref()) {
            Some(x) => Ok(x),
            None => bail!("expected reference at argument {i}"),
        }
    }
    fn ro(&self, i: usize) -> Option<u64> {
        self.get(i).and_then(|v| v.as_ref())
    }
    fn at(&self, i: usize) -> &Value<'a> {
        self.get(i).unwrap_or(&NULL)
    }
}

/// Zero-based position of a one-based IFC index (`CoordIndex`, `PnIndex`,
/// `IfcLineIndex`, ...), or `None` when it is below 1. Never overflows.
pub(crate) fn index1(i: i64) -> Option<usize> {
    if i >= 1 {
        usize::try_from(i - 1).ok()
    } else {
        None
    }
}

/// The coordinates of an IfcCartesianPoint / IfcDirection list (or one
/// entry of an IfcCartesianPointList): missing components are 0.
pub(crate) fn v3_from(v: &Value) -> V3 {
    let c = v.as_f64s().unwrap_or_default();
    v3(c.first().copied().unwrap_or(0.0), c.get(1).copied().unwrap_or(0.0), c.get(2).copied().unwrap_or(0.0))
}

impl<'m> Kernel<'m> {
    /// A kernel with default units and nothing read from the model yet.
    fn bare(model: &'m Model, settings: Settings) -> Kernel<'m> {
        Kernel {
            model,
            settings,
            length_unit: 1.0,
            angle_unit: 1.0,
            eps: tol::EPS_M,
            placements: Placements::default(),
            styles: FxMap::default(),
            product_colors: FxMap::default(),
            openings: FxMap::default(),
            map_cache: RwLock::new(FxMap::default()),
            shared_reps: crate::FxSet::default(),
        }
    }

    /// Prepare a kernel: reads units, object placements, styles and opening relationships.
    pub fn new(model: &'m Model, settings: Settings) -> Kernel<'m> {
        let t = crate::trace::Timer::start();
        let mut k = Kernel::bare(model, settings);
        k.read_units();
        k.eps = tol::model_eps(k.length_unit);
        k.read_placements();
        k.read_styles();
        k.read_openings();
        k.read_shared_reps();
        log::debug!(target: "ifcnext::geom", "geometry kernel ready: length unit {} m, {} products with openings, {} shared representations, {t}", k.length_unit, k.openings.len(), k.shared_reps.len());
        k
    }

    /// `(length unit in metres, plane angle unit in radians)` without the
    /// whole-model preparation [`Kernel::new`] does (cheap on huge files).
    pub fn units(model: &'m Model) -> (f64, f64) {
        let mut k = Kernel::bare(model, Settings::default());
        k.read_units();
        (k.length_unit, k.angle_unit)
    }

    /// Factor converting the plane angles `values` to radians. Some
    /// exporters write degrees in radian models: a value beyond a full turn
    /// there means the whole set is in degrees.
    pub(crate) fn angle_factor(&self, values: impl IntoIterator<Item = f64>) -> f64 {
        let radian_model = (self.angle_unit - 1.0).abs() < tol::RADIAN_UNIT_EPS;
        if radian_model && values.into_iter().any(|v| v.abs() > tol::MAX_RADIANS) {
            PI / 180.0
        } else {
            self.angle_unit
        }
    }

    /// Decode `#id` into (type, args).
    pub(crate) fn ent(&self, id: u64) -> Result<(&'m str, Vec<Value<'m>>)> {
        let e = match self.model.get(id) {
            Some(e) => e,
            None => bail!("dangling reference #{id}"),
        };
        Ok((e.type_name(), e.args()?))
    }

    // ------------------------------------------------------------ units

    fn unit_factor(&self, id: u64, depth: usize) -> Option<(String, f64)> {
        let (ty, a) = self.ent(id).ok()?;
        let kind = a.at(1).as_enum()?.to_string();
        match ty {
            "IFCSIUNIT" => Some((kind, si_prefix(a.at(2).as_enum()))),
            "IFCCONVERSIONBASEDUNIT" | "IFCCONVERSIONBASEDUNITWITHOFFSET" if depth < 4 => {
                let (_, m) = self.ent(a.ro(3)?).ok()?;
                let v = m.at(0).as_f64()?;
                let base = m.ro(1).and_then(|u| self.unit_factor(u, depth + 1)).map(|x| x.1).unwrap_or(1.0);
                Some((kind, v * base))
            }
            _ => None,
        }
    }

    fn read_units(&mut self) {
        let ua = self
            .model
            .by_type("IFCPROJECT")
            .next()
            .and_then(|p| p.args().ok()?.ro(8))
            .or_else(|| self.model.by_type("IFCUNITASSIGNMENT").next().map(|e| e.id()));
        let Some(ua) = ua else { return };
        let Ok((_, a)) = self.ent(ua) else { return };
        for u in a.at(0).as_refs() {
            if let Some((kind, f)) = self.unit_factor(u, 0) {
                match kind.as_str() {
                    "LENGTHUNIT" if f > 0.0 => self.length_unit = f,
                    "PLANEANGLEUNIT" if f > 0.0 => self.angle_unit = f,
                    _ => {}
                }
            }
        }
    }

    // ------------------------------------------------------------ placements

    pub(crate) fn point(&self, v: &Value) -> Result<V3> {
        let id = match v.as_ref() {
            Some(id) => id,
            None => bail!("expected point reference"),
        };
        let (_, a) = self.ent(id)?;
        Ok(v3_from(a.at(0)))
    }

    pub(crate) fn direction(&self, v: &Value) -> Option<V3> {
        let (_, a) = self.ent(v.as_ref()?).ok()?;
        v3_from(a.at(0)).norm()
    }

    /// IfcAxis2Placement2D/3D, IfcAxis1Placement (or `$` → identity).
    pub(crate) fn placement(&self, v: &Value) -> Result<Tf> {
        let Some(id) = v.as_ref() else { return Ok(Tf::IDENTITY) };
        let (ty, a) = self.ent(id)?;
        let o = self.point(a.at(0))?;
        Ok(match ty {
            "IFCAXIS2PLACEMENT3D" => frame(o, self.direction(a.at(1)), self.direction(a.at(2))),
            "IFCAXIS2PLACEMENT2D" => frame(o, None, self.direction(a.at(1))),
            "IFCAXIS1PLACEMENT" => frame(o, self.direction(a.at(1)), None),
            _ => bail!("unsupported placement {ty}"),
        })
    }

    /// IfcCartesianTransformationOperator2D/3D (incl. non-uniform).
    pub(crate) fn transform_op(&self, v: &Value) -> Result<Tf> {
        let Some(id) = v.as_ref() else { return Ok(Tf::IDENTITY) };
        let (ty, a) = self.ent(id)?;
        let o = self.point(a.at(2))?;
        let s = a.fo(3).unwrap_or(1.0);
        let three = ty.contains("3D");
        let ax1 = self.direction(a.at(0));
        let ax2 = self.direction(a.at(1));
        // IfcBaseAxis: the axes may form a left-handed (mirroring) frame;
        // `Mesh::transform` reverses the winding of such placements
        let (x, y, z) = if three {
            // z = Axis3 or (0,0,1); x = IfcFirstProjAxis(z, Axis1)
            let z = self.direction(a.at(4)).unwrap_or(V3::Z);
            let f = frame(V3::ZERO, Some(z), ax1);
            // y = IfcSecondProjAxis(z, x, Axis2): Axis2, or (0,1,0), with its z
            // and x parts taken out. Its sign is kept, so it may mirror; z × x
            // only when it is degenerate
            let y = ax2.unwrap_or(V3::Y);
            let y = (y - f.z * y.dot(f.z) - f.x * y.dot(f.x)).norm().unwrap_or(f.y);
            (f.x, y, f.z)
        } else {
            let perp = |d: V3| v3(-d.y, d.x, 0.0);
            let flat = |d: Option<V3>| d.and_then(|d| v3(d.x, d.y, 0.0).norm());
            match (flat(ax1), flat(ax2)) {
                // x = Axis1, y = its orthogonal complement, turned to Axis2's side
                (Some(x), ax2) => {
                    let y = perp(x);
                    (x, if ax2.is_some_and(|d| d.dot(y) < 0.0) { -y } else { y }, V3::Z)
                }
                // y = Axis2, x = minus its orthogonal complement (right-handed)
                (None, Some(y)) => (-perp(y), y, V3::Z),
                (None, None) => (V3::X, V3::Y, V3::Z),
            }
        };
        let (s2, s3) = if ty.ends_with("NONUNIFORM") {
            if three {
                (a.fo(5).unwrap_or(s), a.fo(6).unwrap_or(s))
            } else {
                (a.fo(4).unwrap_or(s), 1.0)
            }
        } else {
            (s, if three { s } else { 1.0 })
        };
        Ok(Tf { x: x * s, y: y * s2, z: z * s3, t: o })
    }

    fn object_placement(&self, id: u64, depth: usize, memo: &mut Placements) -> Tf {
        if let Some(t) = memo.tf.get(&id) {
            return *t;
        }
        let tf = match self.object_placement_uncached(id, depth, memo) {
            Ok(tf) => tf,
            Err(e) => {
                memo.issues.insert(id, format!("placement #{id}: {e}; identity used"));
                Tf::IDENTITY
            }
        };
        memo.tf.insert(id, tf);
        tf
    }

    /// World transform of object placement `id`: its parent's (`PlacementRelTo`) times its own.
    fn object_placement_uncached(&self, id: u64, depth: usize, memo: &mut Placements) -> Result<Tf> {
        let (ty, a) = self.ent(id)?;
        let local = match ty {
            "IFCLOCALPLACEMENT" => 1, // RelativePlacement
            "IFCLINEARPLACEMENT" => 2, // IFC4X3: the derived CartesianPosition is stored explicitly
            _ => bail!("{ty} is not supported"),
        };
        let parent = match a.ro(0) {
            Some(p) if depth < 64 => {
                let tf = self.object_placement(p, depth + 1, memo);
                // a placement on a broken parent is misplaced as well
                if let Some(issue) = memo.issues.get(&p).cloned() {
                    memo.issues.insert(id, issue);
                }
                tf
            }
            Some(p) => {
                memo.issues.insert(id, format!("placement #{id}: chain too deep, parent #{p} ignored"));
                Tf::IDENTITY
            }
            None => Tf::IDENTITY,
        };
        Ok(parent.mul(&self.placement(a.at(local))?))
    }

    fn read_placements(&mut self) {
        let ids: Vec<u64> = ["IFCLOCALPLACEMENT", "IFCLINEARPLACEMENT", "IFCGRIDPLACEMENT"].iter().flat_map(|ty| self.model.by_type(ty).map(|e| e.id())).collect();
        // in parallel, each piece with its own memo (shared parents are read once per piece)
        let pieces: Vec<Placements> = ids
            .par_chunks(PREP_CHUNK)
            .map(|c| {
                let mut memo = Placements::default();
                for &id in c {
                    self.object_placement(id, 0, &mut memo);
                }
                memo
            })
            .collect();
        let mut all = Placements::default();
        all.tf.reserve(ids.len());
        for p in pieces {
            all.tf.extend(p.tf);
            all.issues.extend(p.issues);
        }
        self.placements = all;
    }

    /// World transform of an `IfcObjectPlacement`.
    pub fn object_transform(&self, id: u64) -> Tf {
        self.placements.tf.get(&id).copied().unwrap_or(Tf::IDENTITY)
    }

    /// Why object placement `id` (or one it is relative to) fell back to identity.
    fn placement_issue(&self, id: Option<u64>) -> Option<&String> {
        self.placements.issues.get(&id?)
    }

    // ------------------------------------------------------------ styles

    fn colour_of_style(&self, id: u64, depth: usize) -> Option<Rgba> {
        if depth > 6 {
            return None;
        }
        let (ty, a) = self.ent(id).ok()?;
        match ty {
            "IFCPRESENTATIONSTYLEASSIGNMENT" => a.at(0).as_refs().into_iter().find_map(|s| self.colour_of_style(s, depth + 1)),
            "IFCSURFACESTYLE" => a.at(2).as_refs().into_iter().find_map(|s| self.colour_of_style(s, depth + 1)),
            "IFCSURFACESTYLESHADING" | "IFCSURFACESTYLERENDERING" => {
                let (cty, c) = self.ent(a.ro(0)?).ok()?;
                if cty != "IFCCOLOURRGB" {
                    return None;
                }
                let t = a.fo(1).unwrap_or(0.0).clamp(0.0, 1.0);
                let ch = |i: usize| c.fo(i).unwrap_or(0.8).clamp(0.0, 1.0) as f32;
                Some([ch(1), ch(2), ch(3), (1.0 - t) as f32])
            }
            "IFCSTYLEDITEM" => a.at(1).as_refs().into_iter().find_map(|s| self.colour_of_style(s, depth + 1)),
            _ => None,
        }
    }

    fn read_styles(&mut self) {
        let m = self.model;
        let styled: Vec<(u64, Rgba)> = m
            .by_type("IFCSTYLEDITEM")
            .collect::<Vec<_>>()
            .par_iter()
            .filter_map(|e| {
                let a = e.args().ok()?;
                Some((a.ro(0)?, self.colour_of_style(e.id(), 0)?))
            })
            .collect();
        self.styles = styled.into_iter().collect();
        // material colours (IfcMaterialDefinitionRepresentation)
        let mut mat: FxMap<u64, Rgba> = FxMap::default();
        for e in m.by_type("IFCMATERIALDEFINITIONREPRESENTATION") {
            let Ok(a) = e.args() else { continue };
            let Some(mid) = a.ro(3) else { continue };
            let c = a.at(2).as_refs().into_iter().find_map(|rep| {
                let (_, ra) = self.ent(rep).ok()?;
                ra.at(3).as_refs().into_iter().find_map(|si| self.colour_of_style(si, 0))
            });
            if let Some(c) = c {
                mat.insert(mid, c);
            }
        }
        if mat.is_empty() {
            return;
        }
        for e in m.by_type("IFCRELASSOCIATESMATERIAL") {
            let Ok(a) = e.args() else { continue };
            let Some(rm) = a.ro(5) else { continue };
            let ids = crate::common::material_ids(m, rm);
            if let Some(c) = ids.iter().find_map(|i| mat.get(i)) {
                for o in a.at(4).as_refs() {
                    self.product_colors.entry(o).or_insert(*c);
                }
            }
        }
    }

    fn read_openings(&mut self) {
        let rels: Vec<_> = self.model.by_type("IFCRELVOIDSELEMENT").collect();
        let pairs: Vec<(u64, u64)> = rels
            .par_iter()
            .filter_map(|e| {
                let a = e.args().ok()?;
                Some((a.ro(4)?, a.ro(5)?))
            })
            .collect();
        // in file order, as before
        for (host, op) in pairs {
            self.openings.entry(host).or_default().push(op);
        }
    }

    /// Mapped representations placed at least `settings.instancing` times.
    fn read_shared_reps(&mut self) {
        let min = self.settings.instancing;
        if min == 0 {
            return;
        }
        let items: Vec<_> = self.model.by_type("IFCMAPPEDITEM").collect();
        let reps: Vec<u64> = items.par_iter().filter_map(|e| e.args().ok()?.ro(0).and_then(|map| self.ent(map).ok()).and_then(|(_, ma)| ma.ro(1))).collect();
        let mut uses: FxMap<u64, usize> = FxMap::default();
        for rep in reps {
            *uses.entry(rep).or_default() += 1;
        }
        self.shared_reps = uses.into_iter().filter(|&(_, n)| n >= min).map(|(r, _)| r).collect();
    }

    // ------------------------------------------------------------ products

    /// Ids of all products with geometry that pass the include/exclude filter.
    pub fn products(&self) -> Vec<u64> {
        let up = |v: &Vec<String>| v.iter().map(|s| s.to_ascii_uppercase()).collect::<Vec<_>>();
        let (inc, exc) = (up(&self.settings.include), up(&self.settings.exclude));
        let mut out = Vec::new();
        for (name, _) in self.model.type_counts() {
            if (!inc.is_empty() && !inc.iter().any(|t| t == name)) || (exc.iter().any(|t| t == name) && !inc.iter().any(|t| t == name)) {
                continue;
            }
            // IfcProduct: (GlobalId, OwnerHistory, Name, Description, ObjectType, ObjectPlacement, Representation, ...)
            let rooted = |a: &[Value]| a.len() >= 7 && a[0].as_str().is_some_and(|g| g.len() == 22);
            let shaped = |a: &[Value]| {
                rooted(a) && (a[5].is_null() || a[5].as_ref().is_some()) && a[6].as_ref().is_some_and(|r| self.model.type_of(r) == Some("IFCPRODUCTDEFINITIONSHAPE"))
            };
            let ents: Vec<_> = self.model.by_type(name).collect();
            // the first readable instance tells whether the type is structurally a product
            let Some((first, a)) = ents.iter().enumerate().find_map(|(i, e)| e.args().ok().map(|a| (i, a))) else { continue };
            if !rooted(&a) {
                continue;
            }
            out.par_extend(ents[first..].par_iter().filter(|e| e.args().is_ok_and(|a| shaped(&a))).map(|e| e.id()));
        }
        out.sort_unstable();
        out
    }

    fn select_reps(&self, pds: u64) -> Result<Vec<u64>> {
        let (_, a) = self.ent(pds)?;
        let mut body = vec![];
        let mut facet = vec![];
        let mut other = vec![];
        for r in a.at(2).as_refs() {
            let (_, ra) = self.ent(r)?;
            let ident = ra.at(1).as_str().map(|s| s.to_ascii_lowercase());
            let rtype = ra.at(2).as_str().map(|s| s.to_ascii_lowercase()).unwrap_or_default();
            if let Some(ctx) = ra.ro(0) {
                if let Ok((_, ca)) = self.ent(ctx) {
                    if ca.at(1).as_str().is_some_and(|t| t.eq_ignore_ascii_case("plan")) {
                        continue;
                    }
                }
            }
            match ident.as_deref() {
                Some("body") => body.push(r),
                Some("facetation") | Some("body-fallback") => facet.push(r),
                None | Some("")
                    if !matches!(rtype.as_str(), "curve2d" | "curve3d" | "curve" | "geometriccurveset" | "annotation2d" | "point" | "pointcloud" | "boundingbox") => {
                        other.push(r)
                    }
                _ => {}
            }
        }
        Ok(if !body.is_empty() { body } else if !facet.is_empty() { facet } else { other })
    }

    /// Parts of representation `rep`, taken from `budget`. An item that fails
    /// is skipped with a warning; going past the budget fails the whole
    /// representation.
    fn rep_parts(&self, rep: u64, warnings: &mut Vec<String>, depth: usize, budget: &mut Budget) -> Result<Vec<Part>> {
        let (_, a) = self.ent(rep)?;
        let mut out = vec![];
        for it in a.at(3).as_refs() {
            if let Err(e) = self.item(it, &Tf::IDENTITY, None, &mut out, warnings, depth, budget) {
                if budget.fatal() {
                    return Err(e);
                }
                warnings.push(format!("#{it}: {e}"));
            }
        }
        Ok(out)
    }

    /// Parts of a mapped representation, built once per kernel (with a
    /// budget of its own, so that it does not depend on its first user). Its
    /// warnings are cached with it and reported to every product that uses it.
    /// A representation that maps itself, directly or through other maps,
    /// fails (and marks `parent` cyclic) instead of being copied into itself.
    fn mapped_parts(&self, rep: u64, warnings: &mut Vec<String>, depth: usize, parent: &mut Budget) -> Result<Arc<MappedRep>> {
        let cached = self.map_cache.read().unwrap().get(&rep).cloned();
        let m = match cached {
            Some(m) => m,
            None => {
                if parent.maps.contains(&rep) {
                    parent.cyclic = true;
                    bail!("cyclic mapped representation #{rep}");
                }
                let mut w = vec![];
                let mut budget = Budget::new();
                budget.maps = parent.maps.iter().copied().chain([rep]).collect();
                let (parts, over_budget) = match self.rep_parts(rep, &mut w, depth, &mut budget) {
                    Ok(parts) => (parts, false),
                    // cached as well: every later use fails at once
                    Err(_) if budget.exceeded => (vec![], true),
                    // not cached: any later use finds the cycle again at once
                    Err(e) if budget.cyclic => {
                        parent.cyclic = true;
                        return Err(e);
                    }
                    Err(e) => return Err(e),
                };
                let triangles = parts.iter().map(Part::triangle_count).sum();
                let m = Arc::new(MappedRep { parts, triangles, over_budget, warnings: w, shared: OnceLock::new() });
                self.map_cache.write().unwrap().insert(rep, m.clone());
                m
            }
        };
        extend_warnings(warnings, &m.warnings);
        Ok(m)
    }

    /// Tessellate one representation item into `out` (transformed by `tf`),
    /// taking its triangles from `budget`.
    #[allow(clippy::too_many_arguments)]
    fn item(&self, id: u64, tf: &Tf, color: Option<Rgba>, out: &mut Vec<Part>, warnings: &mut Vec<String>, depth: usize, budget: &mut Budget) -> Result<()> {
        if depth > 16 {
            bail!("mapped item nesting too deep");
        }
        let (ty, a) = self.ent(id)?;
        let color = self.styles.get(&id).copied().or(color);
        if ty == "IFCMAPPEDITEM" {
            let (_, ma) = self.ent(a.r(0)?)?;
            let origin = self.placement(ma.at(0))?;
            let target = self.transform_op(a.at(1))?;
            let t = tf.mul(&target).mul(&origin);
            let rep = ma.r(1)?;
            let m = self.mapped_parts(rep, warnings, depth + 1, budget)?;
            if m.over_budget {
                return Err(budget.exceed());
            }
            // checked before copying: nested maps would copy the limit again at every level
            budget.take(m.triangles)?;
            // only a product's own items are shared: nested maps are part of their parent's mesh.
            // A representation placed without scaling is cleaned up once for all the products
            // that place it, shared or not: `shape_of` gives each product its copy at the end.
            if depth == 0 && (self.shared_reps.contains(&rep) || is_rigid(&t)) && m.parts.len() <= SHARED_PARTS_MAX {
                let meshes = m.shared.get_or_init(|| m.parts.iter().map(|p| Arc::new(self.clean(p.mesh.clone()))).collect());
                for (i, (p, mesh)) in m.parts.iter().zip(meshes).enumerate() {
                    if !mesh.tri.is_empty() {
                        let instance = Instance { key: rep << 16 | i as u64, mesh: mesh.clone(), transform: t };
                        out.push(Part { mesh: Mesh::default(), color: p.color.or(color), instance: Some(instance) });
                    }
                }
                return Ok(());
            }
            for p in &m.parts {
                out.push(Part { mesh: p.mesh.clone().transformed(&t), color: p.color.or(color), instance: None });
            }
            return Ok(());
        }
        let mut m = self.solid(id)?;
        if m.is_empty() {
            return Ok(());
        }
        budget.take(m.tri.len())?;
        m.transform(tf);
        out.push(Part { mesh: m, color, instance: None });
        Ok(())
    }

    /// Merged mesh of a single representation item (in its own coordinates).
    pub fn item_mesh(&self, id: u64) -> Result<Mesh> {
        let mut parts = vec![];
        let mut w = vec![];
        self.item(id, &Tf::IDENTITY, None, &mut parts, &mut w, 0, &mut Budget::new())?;
        let mut m = Mesh::default();
        parts.iter().for_each(|p| m.append(&p.resolved()));
        Ok(m)
    }

    /// Body geometry of a product (or opening), merged, in object coordinates.
    /// Fails when it has more than [`TRIANGLES_MAX`] triangles.
    fn body_parts(&self, a: &[Value], warnings: &mut Vec<String>) -> Result<Vec<Part>> {
        let Some(pds) = a.ro(6) else { return Ok(vec![]) };
        let mut parts = vec![];
        let mut budget = Budget::new();
        for rep in self.select_reps(pds)? {
            parts.extend(self.rep_parts(rep, warnings, 0, &mut budget)?);
        }
        Ok(parts)
    }

    /// Tessellate one product.
    pub fn shape(&self, id: u64) -> Result<Option<Shape>> {
        // a product that takes long is logged (not in the browser: no clock there)
        #[cfg(not(target_arch = "wasm32"))]
        let t0 = std::time::Instant::now();
        let r = self.shape_of(id);
        if log::log_enabled!(target: "ifcnext::geom", log::Level::Warn) {
            let ty = || self.model.type_of(id).unwrap_or("?");
            #[cfg(not(target_arch = "wasm32"))]
            {
                let ms = t0.elapsed().as_secs_f64() * 1e3;
                if ms >= 100.0 {
                    let tris = r.as_ref().ok().and_then(|s| s.as_ref()).map_or(0, Shape::triangle_count);
                    log::info!(target: "ifcnext::geom", "#{id} {}: slow: {ms:.0} ms, {tris} triangles", ty());
                }
            }
            match &r {
                Err(e) => log::warn!(target: "ifcnext::geom", "#{id} {}: no geometry: {}", ty(), crate::trace::redact(&e.0)),
                Ok(None) => log::debug!(target: "ifcnext::geom", "#{id} {}: skipped: no body geometry", ty()),
                Ok(Some(s)) if !s.warnings.is_empty() => {
                    log::debug!(target: "ifcnext::geom", "#{id} {}: {} warnings, the first: {}", ty(), s.warnings.len(), crate::trace::redact(&s.warnings[0]))
                }
                Ok(Some(_)) => {}
            }
        }
        r
    }

    fn shape_of(&self, id: u64) -> Result<Option<Shape>> {
        let e = match self.model.get(id) {
            Some(e) => e,
            None => bail!("#{id} does not exist"),
        };
        let a = e.args()?;
        let placement = a.ro(5).map(|p| self.object_transform(p)).unwrap_or(Tf::IDENTITY);
        let mut warnings: Vec<String> = self.placement_issue(a.ro(5)).cloned().into_iter().collect();
        let mut body = self.body_parts(&a, &mut warnings)?;
        if self.settings.openings && self.openings.contains_key(&id) {
            // an opening cuts this product's copy: it cannot share the mesh
            body = body.into_iter().map(Part::materialized).collect();
        }
        let mut parts: Vec<WorkPart> = body.into_iter().map(|part| WorkPart { part, cut: false, closed: None }).collect();
        if parts.is_empty() {
            return Ok(None);
        }
        let weld_eps = tol::part_weld_eps(self.length_unit);
        if self.settings.openings {
            self.subtract_openings(id, &placement, &mut parts, weld_eps, &mut warnings);
        }
        let fallback = self.product_colors.get(&id).copied();
        let parts: Vec<Part> = parts
            .into_iter()
            .map(|w| self.finalize_part(w, weld_eps, fallback))
            .filter(|p| !p.is_empty())
            // a representation that is not shared was only cleaned up once: the product gets its copy
            .map(|p| if p.instance.as_ref().is_some_and(|i| !self.shared_reps.contains(&(i.key >> 16))) { p.materialized() } else { p })
            .collect();
        if parts.is_empty() {
            return Ok(None);
        }
        Ok(Some(Shape {
            id,
            guid: a.at(0).as_str().map(|s| s.into_owned()).unwrap_or_default(),
            name: a.at(2).as_str().map(|s| s.into_owned()).unwrap_or_default(),
            ty: e.type_name().to_string(),
            placement,
            parts,
            warnings,
        }))
    }

    /// Subtract the openings voiding product `id` (placed at `placement`) from its parts.
    fn subtract_openings(&self, id: u64, placement: &Tf, parts: &mut [WorkPart], weld_eps: f64, warnings: &mut Vec<String>) {
        let Some(ops) = self.openings.get(&id) else { return };
        let inv = placement.inverse().unwrap_or(Tf::IDENTITY);
        // all cutters first, so that each part can take the exact box path
        let mut cutters = vec![];
        for &op in ops {
            if let Err(er) = self.opening_cutters(op, &inv, weld_eps, &mut cutters, warnings) {
                warnings.push(format!("opening #{op}: {er}"));
            }
        }
        if cutters.is_empty() {
            return;
        }
        // an opening a part already has (exporters such as Revit's IFC4
        // Reference View write walls with their holes cut), or that does not
        // reach it, is not cut: see `cut_needed`. Each part on its own.
        let (mut skipped, mut tested) = (0, 0);
        for w in parts.iter_mut() {
            w.part.mesh.weld(weld_eps);
            let closed = w.part.mesh.is_closed();
            w.closed = Some(closed);
            let keep: Vec<boxcut::Cutter> = cutters.iter().filter(|c| cut_needed(c, &w.part.mesh, closed, weld_eps)).cloned().collect();
            tested += cutters.len();
            skipped += cutters.len() - keep.len();
            if !keep.is_empty() {
                subtract_cutters(w, &keep, weld_eps);
            }
        }
        if skipped > 0 {
            log::debug!(target: "ifcnext::geom", "#{id}: {skipped} of {tested} (part, opening) pairs need no cut");
        }
    }

    /// Push the body parts of opening `op` to `cutters`, in the host's
    /// object coordinates (`inv` maps world coordinates to them).
    fn opening_cutters(&self, op: u64, inv: &Tf, weld_eps: f64, cutters: &mut Vec<boxcut::Cutter>, warnings: &mut Vec<String>) -> Result<()> {
        let oa = self.ent(op)?.1;
        if let Some(issue) = self.placement_issue(oa.ro(5)) {
            warnings.push(format!("opening #{op}: {issue}"));
        }
        let rel = inv.mul(&oa.ro(5).map(|p| self.object_transform(p)).unwrap_or(Tf::IDENTITY));
        for p in self.body_parts(&oa, warnings)? {
            // `resolved`: an opening placed as a mapped item has its triangles in the instance
            let mut cutter = p.resolved().into_owned().transformed(&rel);
            cutter.weld(weld_eps);
            if !cutter.is_closed() {
                warnings.push(format!("opening #{op} is not a closed solid; skipped"));
                continue;
            }
            cutter.orient_outward();
            cutters.push(boxcut::Cutter::new(cutter, weld_eps));
        }
        Ok(())
    }

    /// Final clean-up of a part and its fallback (material) colour.
    fn finalize_part(&self, w: WorkPart, weld_eps: f64, fallback: Option<Rgba>) -> Part {
        let mut p = w.part;
        if p.instance.is_some() {
            // the shared mesh was cleaned once, in `clean`
            p.color = p.color.or(fallback);
            return p;
        }
        // boolean results are already cleaned at rounding tolerance;
        // re-welding them coarsely would collapse slivers and open them
        if w.cut {
            repair(&mut p.mesh);
        } else if self.settings.weld {
            p.mesh.weld(weld_eps);
            // sew T-junctions present in the source data (faceted breps
            // and face sets exported with split edges)
            if !p.mesh.is_closed() {
                p.mesh.fix_t_junctions(weld_eps);
            }
        }
        p.color = p.color.or(fallback);
        p
    }

    /// The clean-up [`finalize_part`](Kernel::finalize_part) does to an uncut part.
    fn clean(&self, mut m: Mesh) -> Mesh {
        if self.settings.weld {
            let eps = tol::part_weld_eps(self.length_unit);
            m.weld(eps);
            if !m.is_closed() {
                m.fix_t_junctions(eps);
            }
        }
        m
    }

    /// Tessellate all products in parallel. Returns shapes (sorted by id)
    /// and `(id, error)` for products that failed entirely.
    pub fn shapes(&self) -> (Vec<Shape>, Vec<(u64, String)>) {
        let ids = self.products();
        let res: Vec<(u64, std::result::Result<Option<Shape>, String>)> = ids
            .par_iter()
            .map(|&id| {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.shape(id)));
                (
                    id,
                    match r {
                        Ok(Ok(s)) => Ok(s),
                        Ok(Err(e)) => Err(e.0),
                        Err(p) => {
                            let msg = p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_default();
                            log::error!(target: "ifcnext::geom", "#{id}: panic while meshing: {msg}");
                            Err("internal panic while meshing".into())
                        }
                    },
                )
            })
            .collect();
        let mut shapes = vec![];
        let mut errors = vec![];
        for (id, r) in res {
            match r {
                Ok(Some(s)) => shapes.push(s),
                Ok(None) => {}
                Err(e) => errors.push((id, e)),
            }
        }
        (shapes, errors)
    }
}

/// Subtract the (non-empty) `cutters` of a product from one of its parts:
/// exactly with [`boxcut`] when it applies, else one BSP boolean each.
/// Whether cutter `c` changes part `m`: some triangle of the part enters
/// the cutter's box (shrunk by 1 % and `eps`, so that faces lying on its
/// sides, as those of a hole already cut, do not count), or, with no
/// triangle in it, the box lies wholly inside the part (a closed solid).
/// An open surface with no triangle in the box has nothing to trim there.
fn cut_needed(c: &boxcut::Cutter, m: &Mesh, closed: bool, eps: f64) -> bool {
    let Some((lo, hi)) = c.bbox else { return false };
    let ext = hi - lo;
    let pad = v3(ext.x * 0.01 + eps, ext.y * 0.01 + eps, ext.z * 0.01 + eps);
    let (blo, bhi) = (lo + pad, hi - pad);
    if blo.x >= bhi.x || blo.y >= bhi.y || blo.z >= bhi.z {
        return true; // too thin to tell: cut
    }
    let (centre, half) = ((blo + bhi) * 0.5, (bhi - blo) * 0.5);
    // a cutter that is not its box (an arched window): the faces in the box
    // must also meet the cutter itself, shrunk by 1 % about its middle
    let mut shrunk: Option<Mesh> = None;
    for t in &m.tri {
        let q = t.map(|i| m.pos[i as usize]);
        let (tlo, thi) = (q[0].min(q[1]).min(q[2]), q[0].max(q[1]).max(q[2]));
        if thi.x < blo.x || thi.y < blo.y || thi.z < blo.z || tlo.x > bhi.x || tlo.y > bhi.y || tlo.z > bhi.z {
            continue;
        }
        if !triangle_meets_box(centre, half, q) {
            continue;
        }
        if c.is_box {
            return true;
        }
        let k = shrunk.get_or_insert_with(|| {
            let mid = (lo + hi) * 0.5;
            Mesh { pos: c.mesh.pos.iter().map(|&p| mid + (p - mid) * 0.98).collect(), tri: c.mesh.tri.clone() }
        });
        if triangle_meets_solid(q, k) {
            return true;
        }
    }
    // no face in the box: it is wholly inside the solid or wholly outside
    closed && inside(m, centre + v3(ext.x * 0.0137, ext.y * 0.0071, ext.z * 0.0193))
}

/// Whether triangle `t` meets the closed mesh `k`: an edge of one crosses
/// a face of the other, or `t` lies inside `k`. Faces in one plane do not count.
fn triangle_meets_solid(t: [V3; 3], k: &Mesh) -> bool {
    let faces = || k.tri.iter().map(|f| f.map(|i| k.pos[i as usize]));
    for f in faces() {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            if segment_hits_triangle(a, b, f[0], f[1], f[2]) {
                return true;
            }
        }
        for (a, b) in [(f[0], f[1]), (f[1], f[2]), (f[2], f[0])] {
            if segment_hits_triangle(a, b, t[0], t[1], t[2]) {
                return true;
            }
        }
    }
    inside(k, (t[0] + t[1] + t[2]) * (1.0 / 3.0))
}

/// Whether `p` is inside the closed mesh `m`: the parity of the faces a
/// ray from it along +x crosses.
fn inside(m: &Mesh, p: V3) -> bool {
    let Some((_, mhi)) = m.bbox() else { return false };
    let far = v3(mhi.x + 1.0 + (mhi.x - p.x).abs(), p.y, p.z);
    let mut hits = 0usize;
    for t in &m.tri {
        let q = t.map(|i| m.pos[i as usize]);
        let (tlo, thi) = (q[0].min(q[1]).min(q[2]), q[0].max(q[1]).max(q[2]));
        if thi.x < p.x || tlo.y > p.y || thi.y < p.y || tlo.z > p.z || thi.z < p.z {
            continue;
        }
        hits += segment_hits_triangle(p, far, q[0], q[1], q[2]) as usize;
    }
    hits % 2 == 1
}

/// Whether triangle `t` meets the box at `c` with half sizes `h` (the
/// separating axis test of Akenine-Möller).
fn triangle_meets_box(c: V3, h: V3, t: [V3; 3]) -> bool {
    let v = [t[0] - c, t[1] - c, t[2] - c];
    let e = [v[1] - v[0], v[2] - v[1], v[0] - v[2]];
    let hs = [h.x, h.y, h.z];
    let comp = |p: V3, i: usize| [p.x, p.y, p.z][i];
    // the box's axes
    for (i, &hi) in hs.iter().enumerate() {
        let (a, b, d) = (comp(v[0], i), comp(v[1], i), comp(v[2], i));
        if a.min(b).min(d) > hi || a.max(b).max(d) < -hi {
            return false;
        }
    }
    // the triangle's normal
    let n = e[0].cross(e[1]);
    let r = h.x * n.x.abs() + h.y * n.y.abs() + h.z * n.z.abs();
    if n.dot(v[0]).abs() > r {
        return false;
    }
    // the nine cross products of the box's axes and the edges
    let axes = [v3(1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0), v3(0.0, 0.0, 1.0)];
    for ed in &e {
        for ax in &axes {
            let a = ax.cross(*ed);
            if a.dot(a) < 1e-24 {
                continue;
            }
            let (p0, p1, p2) = (a.dot(v[0]), a.dot(v[1]), a.dot(v[2]));
            let r = h.x * a.x.abs() + h.y * a.y.abs() + h.z * a.z.abs();
            if p0.min(p1).min(p2) > r || p0.max(p1).max(p2) < -r {
                return false;
            }
        }
    }
    true
}

/// Whether the segment `s0`-`s1` crosses triangle `p q r` (Möller–Trumbore).
fn segment_hits_triangle(s0: V3, s1: V3, p: V3, q: V3, r: V3) -> bool {
    let d = s1 - s0;
    let (e1, e2) = (q - p, r - p);
    let h = d.cross(e2);
    let det = e1.dot(h);
    if det.abs() < 1e-14 {
        return false; // parallel
    }
    let f = 1.0 / det;
    let s = s0 - p;
    let u = f * s.dot(h);
    if !(0.0..=1.0).contains(&u) {
        return false;
    }
    let qv = s.cross(e1);
    let v = f * d.dot(qv);
    if v < 0.0 || u + v > 1.0 {
        return false;
    }
    let t = f * e2.dot(qv);
    (0.0..=1.0).contains(&t)
}

/// Whether `t` moves and turns (or mirrors) without scaling: a mesh cleaned
/// up before it is placed is then the mesh cleaned up after.
fn is_rigid(t: &Tf) -> bool {
    const TOL: f64 = 1e-9;
    [t.x, t.y, t.z].iter().all(|c| (c.dot(*c) - 1.0).abs() <= TOL) && t.x.dot(t.y).abs() <= TOL && t.y.dot(t.z).abs() <= TOL && t.x.dot(t.z).abs() <= TOL
}

fn subtract_cutters(w: &mut WorkPart, cutters: &[boxcut::Cutter], weld_eps: f64) {
    let mesh = &mut w.part.mesh;
    // welded once up front (in subtract_openings): welding boolean output
    // again would collapse slivers and reopen the mesh
    if w.closed.is_none() {
        mesh.weld(weld_eps);
    }
    // an open surface (e.g. a TIN terrain) has no inside: it is trimmed,
    // never closed with the cutter's faces
    let solid = *w.closed.get_or_insert_with(|| mesh.is_closed());
    if solid {
        match boxcut::subtract(mesh, cutters, weld_eps) {
            boxcut::Cut::Unchanged => return,
            boxcut::Cut::Mesh(res) => {
                // exact and watertight: the repair in finalize_part keeps it
                *mesh = res;
                w.cut = true;
                return;
            }
            boxcut::Cut::Fallback => {}
        }
    }
    for c in cutters {
        let res = if solid { boolean(mesh, &c.mesh, Op::Difference) } else { trim(mesh, &c.mesh) };
        if res != *mesh {
            *mesh = res;
            w.cut = true;
        }
    }
}

#[cfg(test)]
mod voided_tests {
    use super::*;

    #[test]
    fn an_opening_the_body_already_has_is_not_cut_again() {
        // a wall 4 x 0.2 x 3 with a 1 x 2 hole from x 1.5 to 2.5: built as three blocks around it
        let (t, eps) = (1e-6, 1e-6);
        let left = Mesh::cuboid(v3(0.0, 0.0, 0.0), v3(1.5, 0.2, 3.0));
        let right = Mesh::cuboid(v3(2.5, 0.0, 0.0), v3(4.0, 0.2, 3.0));
        let top = Mesh::cuboid(v3(1.5, 0.0, 2.0), v3(2.5, 0.2, 3.0));
        let solid = Mesh::cuboid(v3(0.0, 0.0, 0.0), v3(4.0, 0.2, 3.0));
        let hole = boxcut::Cutter::new(Mesh::cuboid(v3(1.5, -0.1, 0.0), v3(2.5, 0.3, 2.0)), t);
        for part in [&left, &right, &top] {
            assert!(!cut_needed(&hole, part, true, eps));
        }
        assert!(cut_needed(&hole, &solid, true, eps));
        // an opening elsewhere: nothing to cut
        let away = boxcut::Cutter::new(Mesh::cuboid(v3(10.0, -0.1, 0.0), v3(11.0, 0.3, 2.0)), t);
        assert!(!cut_needed(&away, &solid, true, eps));
        // a box wholly inside a solid, no face in it: cut
        let block = Mesh::cuboid(v3(0.0, 0.0, 0.0), v3(10.0, 10.0, 10.0));
        let pocket = boxcut::Cutter::new(Mesh::cuboid(v3(4.0, 4.0, 4.0), v3(5.0, 5.0, 5.0)), t);
        assert!(cut_needed(&pocket, &block, true, eps));
        // the same, but the surface is open: nothing to trim inside the box
        assert!(!cut_needed(&pocket, &block, false, eps));
        // a slab-like opening through a slender column, along its length: cut
        let column = Mesh::cuboid(v3(0.0, 0.0, 0.0), v3(0.2, 0.3, 3.0));
        let through = boxcut::Cutter::new(Mesh::cuboid(v3(-0.4, -0.35, 1.0), v3(0.6, 0.65, 1.5)), t);
        assert!(cut_needed(&through, &column, true, eps));
        // a cutter that is not a box (a wedge: half of the box): a face in the
        // empty half of its box is not cut, one in the wedge is
        let wedge = Mesh {
            pos: vec![v3(0.0, 0.0, 0.0), v3(2.0, 0.0, 0.0), v3(0.0, 2.0, 0.0), v3(0.0, 0.0, 1.0), v3(2.0, 0.0, 1.0), v3(0.0, 2.0, 1.0)],
            tri: vec![[0, 2, 1], [3, 4, 5], [0, 1, 4], [0, 4, 3], [1, 2, 5], [1, 5, 4], [2, 0, 3], [2, 3, 5]],
        };
        let w = boxcut::Cutter::new(wedge, t);
        let corner = Mesh { pos: vec![v3(1.7, 1.7, -1.0), v3(1.9, 1.7, 2.0), v3(1.7, 1.9, 2.0)], tri: vec![[0, 1, 2]] };
        let inner = Mesh { pos: vec![v3(0.3, 0.3, -1.0), v3(0.5, 0.3, 2.0), v3(0.3, 0.5, 2.0)], tri: vec![[0, 1, 2]] };
        assert!(!cut_needed(&w, &corner, false, eps));
        assert!(cut_needed(&w, &inner, false, eps));
    }

    #[test]
    fn triangle_box_overlap() {
        let (c, h) = (v3(0.0, 0.0, 0.0), v3(1.0, 1.0, 1.0));
        // crossing the box
        assert!(triangle_meets_box(c, h, [v3(-5.0, 0.0, -5.0), v3(5.0, 0.0, -5.0), v3(0.0, 0.0, 5.0)]));
        // its bounding box overlaps, the triangle passes by a corner
        assert!(!triangle_meets_box(c, h, [v3(1.5, -3.0, 0.0), v3(3.0, -1.5, 0.0), v3(3.0, -3.0, 0.0)]));
        assert!(!triangle_meets_box(c, h, [v3(0.0, 2.5, 0.0), v3(2.5, 0.0, 0.0), v3(2.5, 2.5, 0.0)]));
        // in a plane beside the box
        assert!(!triangle_meets_box(c, h, [v3(-5.0, -5.0, 1.5), v3(5.0, -5.0, 1.5), v3(0.0, 5.0, 1.5)]));
    }

    #[test]
    fn segment_triangle_crossing() {
        let (p, q, r) = (v3(0.0, 0.0, 0.0), v3(1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0));
        assert!(segment_hits_triangle(v3(0.2, 0.2, -1.0), v3(0.2, 0.2, 1.0), p, q, r));
        assert!(!segment_hits_triangle(v3(0.8, 0.8, -1.0), v3(0.8, 0.8, 1.0), p, q, r));
        assert!(!segment_hits_triangle(v3(0.2, 0.2, 0.5), v3(0.2, 0.2, 1.0), p, q, r));
    }
}
