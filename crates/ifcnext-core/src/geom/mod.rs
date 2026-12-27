//! Geometry kernel: IFC products → triangle meshes.
//!
//! All geometry is computed in model length units and in the product's
//! object coordinate system (numerically stable even for georeferenced
//! models far from the origin); [`Shape::placement`] positions it and
//! [`Kernel::length_unit`] converts to metres at export time.

mod boxcut;
mod csg;
mod cut;
mod curve;
mod delaunay;
mod face_colours;
mod opening;
mod placement;
mod profile;
mod region;
mod representation;
mod route;
mod sectioned;
mod solid;
mod style;
mod surface;
mod texture;
pub(crate) mod tol;

pub use face_colours::{FaceColours, Textured};
pub use texture::{mime, Picture, Texture};
pub use csg::{boolean, repair, trim, BooleanOp};
pub use profile::Profile;
pub use solid::{extrude, loft, sweep};
pub use style::{default_color, Finish};
use style::Look;

use crate::math::{v3, Transform, V3};
use crate::mesh::Mesh;
use crate::tess::Sampling;
use crate::{attr, bail, FxMap, FxSet, Model, Result, Value};
use opening::WorkPart;
use placement::Placements;
use rayon::prelude::*;
use representation::MappedRep;
use std::f64::consts::PI;
use std::borrow::Cow;
use std::sync::{Arc, OnceLock, RwLock};

/// RGBA colour, components in 0..1.
pub type Rgba = [f32; 4];

/// Conversion options.
#[derive(Clone, Debug)]
pub struct Settings {
    /// Fewest segments of a full circle. Larger circles get more, see
    /// [`chord_tolerance`](Settings::chord_tolerance).
    pub segments: usize,
    /// Largest distance, in metres, between an arc and the chords drawn for it
    /// (default 1 mm): the larger the radius, the more segments, up to
    /// [`Sampling::MAX`] for a full circle. 0: `segments` whatever the radius.
    pub chord_tolerance: f64,
    /// Subtract `IfcOpeningElement`s from their host elements.
    pub openings: bool,
    /// Only these entity types (upper or mixed case). Empty = all products.
    pub include: Vec<String>,
    /// Skip these entity types. `IfcOpeningElement` also stands for its subtype `IfcOpeningStandardCase`,
    /// and for the cuts and voiding features that are taken out of an element.
    pub exclude: Vec<String>,
    /// Weld vertices and drop degenerate triangles.
    pub weld: bool,
    /// Share the geometry of a mapped representation (IfcRepresentationMap)
    /// that at least this many IfcMappedItems place: its parts come out as
    /// [`Part::instance`] instead of a copied mesh. 0 (the default) never shares.
    pub min_uses_to_share: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            segments: 24,
            chord_tolerance: 0.001,
            openings: true,
            include: vec![],
            exclude: vec!["IFCOPENINGELEMENT".into(), "IFCSPACE".into(), "IFCSPATIALZONE".into()],
            weld: true,
            min_uses_to_share: 0,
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
    /// Name and roughness of that style, if it has them.
    pub finish: Option<Arc<Finish>>,
    /// Geometry shared with other products (see [`Settings::min_uses_to_share`]).
    pub instance: Option<Instance>,
    /// Faces with colours of their own (IfcIndexedColourMap): see [`Shape::by_colour`].
    pub faces: Option<FaceColours>,
    /// The picture on this part, in one that [`Shape::by_look`] gives.
    pub textured: Option<Textured>,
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
    pub transform: Transform,
}

impl Part {
    /// The part's triangles in object coordinates (an instance is placed here).
    pub fn resolved(&self) -> Cow<'_, Mesh> {
        match &self.instance {
            Some(i) => Cow::Owned(i.mesh.as_ref().clone().transformed(&i.transform)),
            None => Cow::Borrowed(&self.mesh),
        }
    }
    /// A copy placed by `t`, with `mesh` or `instance` for its triangles.
    fn placed(&self, mesh: Mesh, instance: Option<Instance>, t: &Transform) -> Part {
        Part { mesh, color: self.color, finish: self.finish.clone(), instance, faces: self.faces.as_ref().map(|f| f.placed(t)), textured: None }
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
            Some(ref i) => Part { mesh: i.mesh.as_ref().clone().transformed(&i.transform), instance: None, ..self },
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
    pub placement: Transform,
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
        let tf = Transform::scale(scale).mul(&self.placement);
        let mut m = Mesh::default();
        for p in &self.parts {
            m.append(&p.resolved());
        }
        m.transformed(&tf)
    }
    /// The volume that the shape encloses, in cubic model units; `None` for a sheet, which
    /// encloses none. All parts count together: they are pieces of one colour, and a solid may
    /// have several. The hairline gaps that a boolean may leave do not count.
    pub fn solid_volume(&self) -> Option<f64> {
        let mut mesh = Mesh::default();
        self.parts.iter().for_each(|p| mesh.append(&p.resolved()));
        // the area vectors of a closed surface add up to zero
        let open = mesh.tri.iter().map(|t| mesh.tri_normal(t)).fold(V3::default(), |sum, n| sum + n).len() * 0.5;
        (open <= 1e-3 * mesh.area()).then(|| mesh.volume().abs())
    }
}

fn si_prefix(p: Option<&str>) -> f64 {
    match p.unwrap_or("").to_ascii_uppercase().as_str() {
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
    styles: FxMap<u64, Look>,
    /// The IfcIndexedColourMap of a face set.
    colour_maps: FxMap<u64, u64>,
    /// Face set → its texture map and the texture (see [`Kernel::read_textures`]).
    texture_maps: FxMap<u64, (u64, std::sync::Arc<Texture>)>,
    product_colors: FxMap<u64, Look>,
    openings: FxMap<u64, Vec<u64>>,
    /// Openings that cut the parts of their host, built on first use.
    shared_openings: FxMap<u64, OnceLock<Arc<opening::SharedOpening>>>,
    map_cache: RwLock<FxMap<u64, Arc<MappedRep>>>,
    /// Curves by the distance along them, read on first use.
    routes: RwLock<FxMap<u64, Arc<route::Route>>>,
    /// Mapped representations shared as [`Instance`]s (see [`Settings::min_uses_to_share`]).
    shared_reps: crate::FxSet<u64>,
}

/// Triangles of a product's parts past which they are finished in parallel:
/// below it, splitting the work costs more than it saves.
const PARALLEL_PARTS_TRIANGLES: usize = 20_000;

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
/// entity id (an operand, curve or profile used twice is built once) and the
/// points produced so far.
pub(crate) struct ItemContext {
    /// Solids by id and by whether they were built to be [`subtracted`](ItemContext::subtracted).
    solids: FxMap<(u64, bool), (Mesh, solid::PostProcess)>,
    curves: FxMap<u64, Vec<V3>>,
    profiles: FxMap<u64, Vec<Profile>>,
    points: usize,
    /// How finely circles are divided.
    sampling: Sampling,
    /// The solid being built is taken away from the item: one that came out
    /// larger than it is would cut too much, so nothing may be left out of it.
    subtracted: bool,
    /// Parts of the item that were left out, and why.
    warnings: Vec<String>,
    /// Set when the item itself was welded on the grid of the product's parts.
    welded: Option<Welded>,
    /// A face on a free-form surface may have more points on its edges than the face across.
    divided: bool,
    /// The first operand of a boolean is an open surface, not a solid.
    open_operand: bool,
}

/// What welding a representation item's faces found.
#[derive(Clone, Copy)]
pub(crate) struct Welded {
    /// Every edge is sewn.
    closed: bool,
    /// Some triangles were turned afterwards.
    turned: bool,
}

impl ItemContext {
    fn new(sampling: Sampling) -> ItemContext {
        ItemContext {
            solids: FxMap::default(),
            curves: FxMap::default(),
            profiles: FxMap::default(),
            points: 0,
            sampling,
            subtracted: false,
            warnings: vec![],
            welded: None,
            divided: false,
            open_operand: false,
        }
    }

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

/// Small accessor helpers over decoded argument lists.
pub(crate) trait ArgsExt<'a> {
    fn number(&self, i: usize) -> Result<f64>;
    fn opt_number(&self, i: usize) -> Option<f64>;
    fn reference(&self, i: usize) -> Result<u64>;
    fn opt_reference(&self, i: usize) -> Option<u64>;
    fn at(&self, i: usize) -> &Value<'a>;
}
const NULL: Value<'static> = Value::Null;
impl<'a> ArgsExt<'a> for [Value<'a>] {
    fn number(&self, i: usize) -> Result<f64> {
        match self.get(i).and_then(|v| v.as_f64()) {
            Some(x) if x.is_finite() => Ok(x),
            _ => bail!("expected number at argument {i}"),
        }
    }
    fn opt_number(&self, i: usize) -> Option<f64> {
        self.get(i).and_then(|v| v.as_f64()).filter(|x| x.is_finite())
    }
    fn reference(&self, i: usize) -> Result<u64> {
        match self.get(i).and_then(|v| v.as_ref()) {
            Some(x) => Ok(x),
            None => bail!("expected reference at argument {i}"),
        }
    }
    fn opt_reference(&self, i: usize) -> Option<u64> {
        self.get(i).and_then(|v| v.as_ref())
    }
    fn at(&self, i: usize) -> &Value<'a> {
        self.get(i).unwrap_or(&NULL)
    }
}

/// Zero-based position of a one-based IFC index (`CoordIndex`, `PnIndex`,
/// `IfcLineIndex`, ...), or `None` when it is below 1. Never overflows.
pub(crate) fn zero_based(i: i64) -> Option<usize> {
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
            colour_maps: FxMap::default(),
            texture_maps: FxMap::default(),
            product_colors: FxMap::default(),
            openings: FxMap::default(),
            shared_openings: FxMap::default(),
            map_cache: RwLock::new(FxMap::default()),
            routes: RwLock::new(FxMap::default()),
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
        k.read_colour_maps();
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

    /// How finely circles are divided, in model units.
    fn sampling(&self) -> Sampling {
        Sampling { min: self.settings.segments, chord: self.settings.chord_tolerance / self.length_unit }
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
    pub(crate) fn type_and_args(&self, id: u64) -> Result<(&'m str, Vec<Value<'m>>)> {
        let e = match self.model.get(id) {
            Some(e) => e,
            None => bail!("dangling reference #{id}"),
        };
        Ok((e.type_name(), e.args()?))
    }

    // ------------------------------------------------------------ units

    fn unit_factor(&self, id: u64, depth: usize) -> Option<(String, f64)> {
        let (ty, a) = self.type_and_args(id).ok()?;
        let kind = crate::units::enum_of(&a, 1)?;
        match ty {
            "IFCSIUNIT" => Some((kind, si_prefix(a.at(2).as_enum()))),
            "IFCCONVERSIONBASEDUNIT" | "IFCCONVERSIONBASEDUNITWITHOFFSET" if depth < crate::units::MAX_UNIT_CHAIN => {
                let (_, m) = self.type_and_args(a.opt_reference(3)?).ok()?;
                let v = m.at(0).as_f64()?;
                let base = m.opt_reference(1).and_then(|u| self.unit_factor(u, depth + 1)).map(|x| x.1).unwrap_or(1.0);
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
            .and_then(|p| p.args().ok()?.opt_reference(8))
            .or_else(|| self.model.by_type("IFCUNITASSIGNMENT").next().map(|e| e.id()));
        let Some(ua) = ua else { return };
        let Ok((_, a)) = self.type_and_args(ua) else { return };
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

    // ------------------------------------------------------------ products

    /// Ids of all products with geometry that pass the include/exclude filter.
    pub fn products(&self) -> Vec<u64> {
        let up = |v: &Vec<String>| v.iter().map(|s| s.to_ascii_uppercase()).collect::<Vec<_>>();
        let (inc, exc) = (up(&self.settings.include), up(&self.settings.exclude));
        // IfcOpeningStandardCase (IFC4) is an opening like any other
        let left_out = |name: &str| exc.iter().any(|t| t == name || (t == "IFCOPENINGELEMENT" && name == "IFCOPENINGSTANDARDCASE"));
        // an IfcEarthworksCut or IfcVoidingFeature is a hole where it is taken out
        // of an element; one on its own (a pit to dig) is the only thing to see
        let holes_left_out = exc.iter().any(|t| t == "IFCOPENINGELEMENT");
        let mut holes: Option<FxSet<u64>> = None;
        let mut out = Vec::new();
        for (name, _) in self.model.type_counts() {
            if (!inc.is_empty() && !inc.iter().any(|t| t == name)) || (left_out(name) && !inc.iter().any(|t| t == name)) {
                continue;
            }
            // IfcProduct: (GlobalId, OwnerHistory, Name, Description, ObjectType, ObjectPlacement, Representation, ...)
            // a product without a valid GlobalId has a shape all the same
            let rooted = |a: &[Value]| a.len() >= 7 && (attr::has_global_id(a) || attr::looks_like_object(a));
            let shaped = |a: &[Value]| {
                rooted(a) && (a[5].is_null() || a[5].as_ref().is_some()) && a[6].as_ref().is_some_and(|r| self.model.type_of(r).is_some_and(crate::common::is_product_shape))
            };
            let ents: Vec<_> = self.model.by_type(name).collect();
            // the first readable instance tells whether the type is structurally a product
            let Some((first, a)) = ents.iter().enumerate().find_map(|(i, e)| e.args().ok().map(|a| (i, a))) else { continue };
            if !rooted(&a) && !attr::looks_like_object(&a) {
                continue;
            }
            let holes = (holes_left_out && crate::types::is_opening(name) && !inc.iter().any(|t| t == name))
                .then(|| &*holes.get_or_insert_with(|| self.openings.values().flatten().copied().collect()));
            let is_hole = |id: u64| holes.is_some_and(|h| h.contains(&id));
            out.par_extend(ents[first..].par_iter().filter(|e| !is_hole(e.id()) && e.args().is_ok_and(|a| shaped(&a))).map(|e| e.id()));
        }
        out.sort_unstable();
        out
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
        let placement = a.opt_reference(5).map(|p| self.object_transform(p)).unwrap_or(Transform::IDENTITY);
        let mut warnings: Vec<String> = self.placement_issue(a.opt_reference(5)).cloned().into_iter().collect();
        let placed = warnings.len();
        let mut parts = self.body_parts(&a, &mut warnings)?;
        // a body none of whose items could be built is a failure, not a product without a body
        if parts.is_empty() && warnings.len() > placed {
            bail!("no geometry could be built: {}", warnings[placed]);
        }
        if self.settings.openings && self.openings.contains_key(&id) {
            // an opening cuts this product's copy: it cannot share the mesh
            parts.iter_mut().filter(|w| w.part.instance.is_some()).for_each(|w| w.part = std::mem::take(&mut w.part).materialized());
        }
        if parts.is_empty() {
            return Ok(None);
        }
        let weld_eps = tol::part_weld_eps(self.length_unit);
        if self.settings.openings {
            self.subtract_openings(id, &placement, &mut parts, weld_eps, &mut warnings);
        }
        let fallback = self.product_colors.get(&id);
        let cut = parts.iter().any(|w| w.cut);
        let finish = |w| {
            let p = self.finalize_part(w, weld_eps, fallback);
            // a representation that is not shared was only cleaned up once: the product gets its copy
            if p.instance.as_ref().is_some_and(|i| !self.shared_reps.contains(&(i.key >> 16))) {
                p.materialized()
            } else {
                p
            }
        };
        // the parts are independent: in parallel when there are several big ones
        let parts: Vec<Part> = if !representation::in_one_thread() && parts.len() > 1 && parts.iter().map(|w| w.part.triangle_count()).sum::<usize>() >= PARALLEL_PARTS_TRIANGLES { parts.into_par_iter().map(finish).collect() } else { parts.into_iter().map(finish).collect() };
        let parts: Vec<Part> = parts.into_iter().filter(|p| !p.is_empty()).collect();
        if parts.is_empty() {
            // openings may take all of a product away; nothing else may do so in silence
            if !cut {
                bail!("no geometry could be built: its body has no volume or area");
            }
            return Ok(None);
        }
        Ok(Some(Shape {
            id,
            guid: attr::text(&a, attr::GLOBAL_ID).unwrap_or_default(),
            name: attr::text(&a, attr::NAME).unwrap_or_default(),
            ty: e.type_name().to_string(),
            placement,
            parts,
            warnings,
        }))
    }

    /// Final clean-up of a part and its fallback (material) colour.
    fn finalize_part(&self, w: WorkPart, weld_eps: f64, fallback: Option<&Look>) -> Part {
        let mut p = w.part;
        if p.instance.is_some() {
            // the shared mesh was cleaned once, in `clean`
            return p.drawn_with(fallback);
        }
        // boolean results are already cleaned at rounding tolerance;
        // re-welding them coarsely would collapse slivers and open them
        if w.cut {
            repair(&mut p.mesh);
        } else if self.settings.weld {
            clean(&mut p.mesh, w.closed, w.of_solids, weld_eps);
        }
        p.drawn_with(fallback)
    }

    /// The clean-up [`finalize_part`](Kernel::finalize_part) does to an uncut part.
    fn clean(&self, mut m: Mesh, closed: Option<bool>, of_solids: bool) -> Mesh {
        if self.settings.weld {
            clean(&mut m, closed, of_solids, tol::part_weld_eps(self.length_unit));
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

/// Weld a part's mesh and sew T-junctions present in the source data (faceted
/// breps and face sets exported with split edges). `closed`: the mesh is
/// welded with `eps` already, and whether every edge is sewn. `of_solids`: it
/// is the result of a boolean, whose thinnest slivers the weld turns into flaps.
fn clean(m: &mut Mesh, closed: Option<bool>, of_solids: bool, eps: f64) {
    match closed {
        Some(true) => {}
        Some(false) => {
            m.fix_t_junctions(eps);
        }
        None => {
            m.weld(eps);
            m.sew(eps);
        }
    }
    if of_solids {
        m.drop_flaps();
    }
}
