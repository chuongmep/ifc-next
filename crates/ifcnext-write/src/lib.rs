//! `ifcnext-write` — a streaming IFC4 / IFC2X3 STEP writer.
//!
//! Host applications (Revit, ArchiCAD, Blender, ...) hand over what they
//! know: storeys, elements with placements, triangle meshes or profile
//! extrusions, types, materials, property sets and quantities. Every entity
//! is written to the output as soon as it is added, so memory stays bounded:
//! the writer only remembers ids (8 bytes per element) for the relationship
//! entities written by [`Writer::finish`].
//!
//! Geometry is written as `IfcTriangulatedFaceSet` (IFC4) or
//! `IfcFacetedBrep` / `IfcShellBasedSurfaceModel` (IFC2X3), and as
//! `IfcExtrudedAreaSolid` when a profile is given.
//!
//! ```no_run
//! use ifcnext_write::*;
//! let mut w = Writer::create("out.ifc", Options::default())?;
//! let l1 = w.add_storey(&StoreyDef { name: "Level 1".into(), elevation: 0.0, ..Default::default() })?;
//! let body = w.add_extrusion(&Extrusion::rectangle(4.0, 0.2, 3.0))?;
//! w.add_element(&ElementDef { class: "IfcWall".into(), name: Some("W1".into()), storey: Some(l1), items: vec![body], ..Default::default() })?;
//! w.finish()?;
//! # Ok::<(), ifcnext_write::Error>(())
//! ```

#![warn(missing_docs)]

#[cfg(feature = "json")]
pub mod args;
pub mod atomic;
pub mod guid;
#[cfg(feature = "json")]
pub mod json;
#[cfg(feature = "json")]
pub mod shapes;
pub mod schema;
pub mod step;

pub use schema::Schema;

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

/// Writer error.
#[derive(Debug, Clone, PartialEq)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error(format!("io: {e}"))
    }
}

/// Result with the writer's [`Error`].
pub type Result<T> = std::result::Result<T, Error>;

macro_rules! bail {
    ($($t:tt)*) => { return Err(Error(format!($($t)*))) };
}

/// STEP instance id of a written entity.
pub type Id = u64;

/// RGBA colour, components in 0..1.
pub type Rgba = [f64; 4];

/// Project length unit. Coordinates and lengths passed to the writer are in
/// this unit; areas and volumes are always m² and m³, masses kg.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum LengthUnit {
    /// Metre (the default).
    #[default]
    Metre,
    /// Centimetre.
    Centimetre,
    /// Millimetre.
    Millimetre,
    /// Foot (0.3048 m).
    Foot,
    /// Inch (0.0254 m).
    Inch,
}

impl LengthUnit {
    /// Parse a unit name or symbol (`m`, `mm`, `millimetre`, `ft`, `inch`, ...), case-insensitive.
    pub fn parse(s: &str) -> Option<LengthUnit> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "m" | "metre" | "meter" | "metres" | "meters" => LengthUnit::Metre,
            "cm" | "centimetre" | "centimeter" => LengthUnit::Centimetre,
            "mm" | "millimetre" | "millimeter" | "millimetres" | "millimeters" => LengthUnit::Millimetre,
            "ft" | "foot" | "feet" => LengthUnit::Foot,
            "in" | "inch" | "inches" => LengthUnit::Inch,
            _ => return None,
        })
    }
    /// Metres per unit.
    pub fn metres(self) -> f64 {
        match self {
            LengthUnit::Metre => 1.0,
            LengthUnit::Centimetre => 0.01,
            LengthUnit::Millimetre => 0.001,
            LengthUnit::Foot => 0.3048,
            LengthUnit::Inch => 0.0254,
        }
    }
}

/// File-level options.
#[derive(Clone, Debug)]
pub struct Options {
    /// Output schema (default IFC4).
    pub schema: Schema,
    /// Project length unit (default metre).
    pub length_unit: LengthUnit,
    /// `IfcProject` name.
    pub project: String,
    /// `IfcSite` name.
    pub site: String,
    /// `IfcBuilding` name.
    pub building: String,
    /// FILE_NAME name (defaults to the output file name).
    pub file_name: String,
    /// Author, for FILE_NAME and the owner history (`Unknown` there when empty).
    pub author: String,
    /// Organization, for FILE_NAME and the owner history (`Unknown` there when empty).
    pub organization: String,
    /// Originating system, e.g. `Revit 2025 (ifcnext exporter)`.
    pub application: String,
    /// Version of the originating application.
    pub application_version: String,
    /// Creation time in seconds since the Unix epoch (default: now).
    pub timestamp: Option<i64>,
    /// When set, generated GlobalIds are derived from this seed and a counter,
    /// so repeated exports produce identical files.
    pub seed: Option<String>,
    /// Stable keys for project / site / building GlobalIds (see [`guid::from_key`]).
    pub project_key: Option<String>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            schema: Schema::Ifc4,
            length_unit: LengthUnit::Metre,
            project: "Project".into(),
            site: "Site".into(),
            building: "Building".into(),
            file_name: String::new(),
            author: String::new(),
            organization: String::new(),
            application: "ifcnext-write".into(),
            application_version: env!("CARGO_PKG_VERSION").into(),
            timestamp: None,
            seed: None,
            project_key: None,
        }
    }
}

/// A rigid placement: origin plus X and Z axes (orthonormalised on write).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// Origin, in the project length unit.
    pub origin: [f64; 3],
    /// X axis direction.
    pub x_axis: [f64; 3],
    /// Z axis direction.
    pub z_axis: [f64; 3],
}

impl Default for Placement {
    fn default() -> Self {
        Placement { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], z_axis: [0.0, 0.0, 1.0] }
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn norm(a: [f64; 3]) -> Option<[f64; 3]> {
    let l = dot(a, a).sqrt();
    (l > 1e-12 && l.is_finite()).then(|| [a[0] / l, a[1] / l, a[2] / l])
}

impl Placement {
    /// A translation to `origin` (world axes).
    pub fn at(origin: [f64; 3]) -> Placement {
        Placement { origin, ..Placement::default() }
    }
    /// From a 4x4 column-major matrix (glTF / OpenGL order). `None` when the
    /// matrix is not rigid (scale, shear, projection).
    pub fn from_matrix(m: &[f64; 16]) -> Option<Placement> {
        let x = [m[0], m[1], m[2]];
        let y = [m[4], m[5], m[6]];
        let z = [m[8], m[9], m[10]];
        let tol = 1e-6;
        let unit = |v: [f64; 3]| (dot(v, v) - 1.0).abs() < tol;
        if !(unit(x) && unit(y) && unit(z)) || dot(x, y).abs() > tol || dot(x, z).abs() > tol || dot(y, z).abs() > tol {
            return None;
        }
        if dot(cross(x, y), z) < 0.0 || m[3].abs() > tol || m[7].abs() > tol || m[11].abs() > tol || (m[15] - 1.0).abs() > tol {
            return None; // mirrored or projective
        }
        Some(Placement { origin: [m[12], m[13], m[14]], x_axis: x, z_axis: z })
    }
    /// Whether the axes are the world axes (only a translation).
    fn is_translation(&self) -> bool {
        self.x_axis == [1.0, 0.0, 0.0] && self.z_axis == [0.0, 0.0, 1.0]
    }
    /// `self` (a world placement) expressed in the coordinates of `parent`
    /// (another world placement).
    pub fn relative_to(&self, parent: &Placement) -> Result<Placement> {
        let d = [self.origin[0] - parent.origin[0], self.origin[1] - parent.origin[1], self.origin[2] - parent.origin[2]];
        if parent.is_translation() {
            return Ok(Placement { origin: d, ..*self });
        }
        let (px, pz) = parent.axes()?;
        let py = cross(pz, px);
        let local = |v: [f64; 3]| [dot(v, px), dot(v, py), dot(v, pz)];
        Ok(Placement { origin: local(d), x_axis: local(self.x_axis), z_axis: local(self.z_axis) })
    }
    /// `local` (in the coordinates of `self`) as a world placement.
    pub fn compose(&self, local: &Placement) -> Result<Placement> {
        if self.is_translation() {
            let o = local.origin;
            return Ok(Placement { origin: [o[0] + self.origin[0], o[1] + self.origin[1], o[2] + self.origin[2]], ..*local });
        }
        let (px, pz) = self.axes()?;
        let py = cross(pz, px);
        let world = |v: [f64; 3]| [px[0] * v[0] + py[0] * v[1] + pz[0] * v[2], px[1] * v[0] + py[1] * v[1] + pz[1] * v[2], px[2] * v[0] + py[2] * v[1] + pz[2] * v[2]];
        let o = world(local.origin);
        Ok(Placement { origin: [o[0] + self.origin[0], o[1] + self.origin[1], o[2] + self.origin[2]], x_axis: world(local.x_axis), z_axis: world(local.z_axis) })
    }
    /// Orthonormal (x, z) axes, or an error when degenerate.
    fn axes(&self) -> Result<([f64; 3], [f64; 3])> {
        let z = norm(self.z_axis).ok_or_else(|| Error("placement z_axis is zero".into()))?;
        let d = dot(self.x_axis, z);
        let x = norm([self.x_axis[0] - d * z[0], self.x_axis[1] - d * z[1], self.x_axis[2] - d * z[2]])
            .ok_or_else(|| Error("placement x_axis is zero or parallel to z_axis".into()))?;
        if !self.origin.iter().all(|v| v.is_finite()) {
            bail!("placement origin is not finite");
        }
        Ok((x, z))
    }
}

/// Extrusion profile, in the XY plane of the extrusion's position.
#[derive(Clone, Debug, PartialEq)]
pub enum Profile {
    /// Centred on the origin.
    Rectangle {
        /// Size along X.
        x: f64,
        /// Size along Y.
        y: f64,
    },
    /// Centred on the origin.
    Circle {
        /// Radius.
        radius: f64,
    },
    /// Closed polygon (do not repeat the first point) with optional holes.
    Polygon {
        /// Outer boundary points.
        outer: Vec<[f64; 2]>,
        /// Inner boundaries (voids), each a closed polygon.
        holes: Vec<Vec<[f64; 2]>>,
    },
}

/// `IfcExtrudedAreaSolid`.
#[derive(Clone, Debug, PartialEq)]
pub struct Extrusion {
    /// The profile to extrude.
    pub profile: Profile,
    /// Position of the profile plane in object coordinates.
    pub position: Placement,
    /// Extrusion direction in the position's coordinates (default +Z).
    pub direction: [f64; 3],
    /// Extrusion length, in the project length unit (must be positive).
    pub depth: f64,
    /// Item colour (takes precedence over the element and material colour).
    pub color: Option<Rgba>,
}

impl Extrusion {
    /// A box `x` by `y` extruded `depth` along +Z, with its base corner at the origin.
    pub fn rectangle(x: f64, y: f64, depth: f64) -> Extrusion {
        Extrusion {
            profile: Profile::Rectangle { x, y },
            position: Placement::at([x / 2.0, y / 2.0, 0.0]),
            direction: [0.0, 0.0, 1.0],
            depth,
            color: None,
        }
    }
}

/// A triangle mesh in object coordinates.
#[derive(Clone, Copy, Debug)]
pub struct Mesh<'a> {
    /// x, y, z per vertex.
    pub positions: &'a [f64],
    /// Three 0-based vertex indices per triangle.
    pub indices: &'a [u32],
    /// Item colour (takes precedence over the element and material colour).
    pub color: Option<Rgba>,
}

/// A property value.
#[derive(Clone, Debug, PartialEq)]
pub enum PropValue {
    /// `IfcLabel` (up to 255 characters).
    Label(String),
    /// `IfcText` (longer text).
    Text(String),
    /// `IfcBoolean`.
    Bool(bool),
    /// `IfcInteger`.
    Integer(i64),
    /// `IfcReal`.
    Real(f64),
    /// An explicit IFC measure / value type, e.g. (`IfcLengthMeasure`, Real(2.5)).
    Typed(String, Box<PropValue>),
}

impl PropValue {
    /// A string value: `IfcLabel`, or `IfcText` when longer than 255 characters.
    pub fn text(s: impl Into<String>) -> PropValue {
        let s = s.into();
        if s.chars().count() > 255 {
            PropValue::Text(s)
        } else {
            PropValue::Label(s)
        }
    }
    fn raw(&self, integer: bool) -> String {
        match self {
            PropValue::Label(s) | PropValue::Text(s) => step::string(s),
            PropValue::Bool(b) => if *b { ".T." } else { ".F." }.into(),
            PropValue::Integer(i) if integer => i.to_string(),
            PropValue::Integer(i) => step::real(*i as f64),
            PropValue::Real(r) if integer => format!("{}", r.round() as i64),
            PropValue::Real(r) => step::real(*r),
            PropValue::Typed(_, v) => v.raw(integer),
        }
    }
    /// The value as a STEP parameter, e.g. `IFCLABEL('x')`.
    pub fn to_step(&self) -> Result<String> {
        self.step()
    }
    fn step(&self) -> Result<String> {
        Ok(match self {
            PropValue::Label(s) => format!("IFCLABEL({})", step::string(s)),
            PropValue::Text(s) => format!("IFCTEXT({})", step::string(s)),
            PropValue::Bool(b) => format!("IFCBOOLEAN({})", if *b { ".T." } else { ".F." }),
            PropValue::Integer(i) => format!("IFCINTEGER({i})"),
            PropValue::Real(r) => format!("IFCREAL({})", step::real(*r)),
            PropValue::Typed(t, v) => {
                if !step::is_identifier(t) {
                    bail!("invalid value type {t:?}");
                }
                let u = t.to_ascii_uppercase();
                let u = if u.starts_with("IFC") { u } else { format!("IFC{u}") };
                let integer = matches!(
                    u.as_str(),
                    "IFCINTEGER" | "IFCPOSITIVEINTEGER" | "IFCDAYINMONTHNUMBER" | "IFCMONTHINYEARNUMBER" | "IFCYEARNUMBER" | "IFCTIMESTAMP" | "IFCINTEGERCOUNTRATEMEASURE"
                );
                format!("{u}({})", v.raw(integer))
            }
        })
    }
}

/// A named property set.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PropertySet {
    /// Property set name, e.g. `Pset_WallCommon`.
    pub name: String,
    /// `(name, value)` pairs, written as `IfcPropertySingleValue`.
    pub properties: Vec<(String, PropValue)>,
}

/// Quantity kind (`IfcQuantityLength`, ...). Length values are in the
/// project length unit, areas m², volumes m³, weights kg, time s.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuantityKind {
    /// `IfcQuantityLength` (project length unit).
    Length,
    /// `IfcQuantityArea` (m²).
    Area,
    /// `IfcQuantityVolume` (m³).
    Volume,
    /// `IfcQuantityCount`.
    Count,
    /// `IfcQuantityWeight` (kg).
    Weight,
    /// `IfcQuantityTime` (s).
    Time,
}

impl QuantityKind {
    /// Parse `length`, `area`, `volume`, `count`, `weight` / `mass` or `time`, case-insensitive, with or without the `IfcQuantity` prefix.
    pub fn parse(s: &str) -> Option<QuantityKind> {
        Some(match s.trim().to_ascii_lowercase().trim_start_matches("ifcquantity") {
            "length" => QuantityKind::Length,
            "area" => QuantityKind::Area,
            "volume" => QuantityKind::Volume,
            "count" => QuantityKind::Count,
            "weight" | "mass" => QuantityKind::Weight,
            "time" => QuantityKind::Time,
            _ => return None,
        })
    }
    /// Guess from a quantity name (`NetVolume` → Volume; default Length).
    pub fn guess(name: &str) -> QuantityKind {
        let n = name.to_ascii_lowercase();
        if n.contains("volume") {
            QuantityKind::Volume
        } else if n.contains("area") {
            QuantityKind::Area
        } else if n.contains("count") || n.starts_with("number") {
            QuantityKind::Count
        } else if n.contains("weight") || n.contains("mass") {
            QuantityKind::Weight
        } else {
            QuantityKind::Length
        }
    }
    /// Entity name, e.g. `IFCQUANTITYLENGTH`.
    pub fn entity(self) -> &'static str {
        match self {
            QuantityKind::Length => "IFCQUANTITYLENGTH",
            QuantityKind::Area => "IFCQUANTITYAREA",
            QuantityKind::Volume => "IFCQUANTITYVOLUME",
            QuantityKind::Count => "IFCQUANTITYCOUNT",
            QuantityKind::Weight => "IFCQUANTITYWEIGHT",
            QuantityKind::Time => "IFCQUANTITYTIME",
        }
    }
}

/// A named quantity set (`IfcElementQuantity`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QuantitySet {
    /// Quantity set name, e.g. `Qto_WallBaseQuantities`.
    pub name: String,
    /// `(name, kind, value)` triples.
    pub quantities: Vec<(String, QuantityKind, f64)>,
}

/// A building storey.
#[derive(Clone, Debug, Default)]
pub struct StoreyDef {
    /// Storey name.
    pub name: String,
    /// Elevation, in the project length unit.
    pub elevation: f64,
    /// LongName.
    pub long_name: Option<String>,
    /// GlobalId (22-character IFC form or UUID); generated when absent.
    pub guid: Option<String>,
    /// Stable key from which the GlobalId is derived when `guid` is absent.
    pub key: Option<String>,
    /// Property sets attached to the storey.
    pub psets: Vec<PropertySet>,
}

/// An element type (`IfcWallType`, `IfcDoorType`, ...).
#[derive(Clone, Debug, Default)]
pub struct TypeDef {
    /// Occurrence class (`IfcWall`) or type class (`IfcWallType`).
    pub class: String,
    /// Type name.
    pub name: Option<String>,
    /// Description.
    pub description: Option<String>,
    /// ElementType label.
    pub element_type: Option<String>,
    /// PredefinedType enumeration value (default `NOTDEFINED`).
    pub predefined_type: Option<String>,
    /// Tag.
    pub tag: Option<String>,
    /// GlobalId (22-character IFC form or UUID); generated when absent.
    pub guid: Option<String>,
    /// Stable key from which the GlobalId is derived when `guid` is absent.
    pub key: Option<String>,
    /// Material (from [`Writer::add_material`]) associated with the type.
    pub material: Option<Id>,
    /// Property sets attached to the type and inherited by its occurrences.
    pub psets: Vec<PropertySet>,
}

/// An element occurrence (or an `IfcSpace`).
#[derive(Clone, Debug, Default)]
pub struct ElementDef {
    /// `IfcWall`, `IfcDoor`, ... (see [`schema::classes`]); unknown classes
    /// become `IfcBuildingElementProxy` with the class in ObjectType.
    pub class: String,
    /// Name.
    pub name: Option<String>,
    /// Description.
    pub description: Option<String>,
    /// ObjectType.
    pub object_type: Option<String>,
    /// Tag.
    pub tag: Option<String>,
    /// PredefinedType enumeration value (default `NOTDEFINED`).
    pub predefined_type: Option<String>,
    /// Spaces: LongName.
    pub long_name: Option<String>,
    /// GlobalId (22-character IFC form or UUID); generated when absent.
    pub guid: Option<String>,
    /// Stable key from which the GlobalId is derived when `guid` is absent.
    pub key: Option<String>,
    /// Containing storey (default: the building).
    pub storey: Option<Id>,
    /// World placement; geometry items are in this placement's coordinates.
    pub placement: Placement,
    /// Geometry items from [`Writer::add_mesh`] / [`Writer::add_extrusion`].
    pub items: Vec<Id>,
    /// Element type (from [`Writer::add_type`]).
    pub type_id: Option<Id>,
    /// Material (from [`Writer::add_material`]).
    pub material: Option<Id>,
    /// Colour for items that have none (else the material colour).
    pub color: Option<Rgba>,
    /// Door / window OverallHeight, in the project length unit.
    pub overall_height: Option<f64>,
    /// Door / window OverallWidth, in the project length unit.
    pub overall_width: Option<f64>,
    /// Property sets attached to the element.
    pub psets: Vec<PropertySet>,
    /// Quantity sets attached to the element.
    pub quantities: Vec<QuantitySet>,
}

/// An opening (`IfcOpeningElement`) that voids a host element, see
/// [`Writer::add_opening`]. A door or window that fills it is linked with
/// [`Writer::add_fill`].
#[derive(Clone, Debug, Default)]
pub struct OpeningDef {
    /// Name.
    pub name: Option<String>,
    /// GlobalId (22-character IFC form or UUID); generated when absent.
    pub guid: Option<String>,
    /// Stable key from which the GlobalId is derived when `guid` is absent.
    pub key: Option<String>,
    /// World placement, as for elements; the geometry items are in its coordinates.
    pub placement: Placement,
    /// The solid cut from the host (extrusions or closed meshes).
    pub items: Vec<Id>,
}

/// What [`Writer::finish`] reports.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    /// Entities written.
    pub entities: u64,
    /// Elements added (spaces excluded).
    pub elements: u64,
    /// Spaces added.
    pub spaces: u64,
    /// Storeys added.
    pub storeys: u64,
    /// Element types added.
    pub types: u64,
    /// Materials added.
    pub materials: u64,
    /// Geometry items (meshes and extrusions) added.
    pub items: u64,
    /// Mesh triangles written.
    pub triangles: u64,
    /// Property and quantity sets written.
    pub psets: u64,
    /// `IfcOpeningElement`s (voids in walls, slabs, ...).
    pub openings: u64,
    /// Non-fatal problems (unknown classes, dropped triangles, ...).
    pub warnings: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Tessellation,
    Brep,
    Surface,
    Swept,
}

struct Storey {
    id: Id,
    placement: Id,
    /// World placement of the storey's object placement.
    frame: Placement,
    elements: Vec<Id>,
    spaces: Vec<Id>,
    /// Already in the file the writer appends to (see [`Writer::append`]).
    existing: bool,
}

/// An existing storey of the file a writer appends to.
#[derive(Clone, Debug)]
pub struct BaseStorey {
    /// The `IfcBuildingStorey`.
    pub id: Id,
    /// Its `IfcLocalPlacement`.
    pub placement: Id,
}

/// What a writer appending to an existing file needs to know about it
/// (see [`Writer::append`]). Every id must exist in that file.
#[derive(Clone, Debug, Default)]
pub struct Base {
    /// First id to use: larger than every id in the file.
    pub next_id: Id,
    /// `IfcOwnerHistory` for new entities (one is created when absent).
    pub owner_history: Option<Id>,
    /// Representation (sub)context for 'Body' shapes.
    pub body_context: Id,
    /// The `IfcProject`.
    pub project: Id,
    /// The `IfcSite`, if any.
    pub site: Option<Id>,
    /// The `IfcBuilding`, if any.
    pub building: Option<Id>,
    /// The building's `IfcLocalPlacement`.
    pub building_placement: Option<Id>,
    /// Existing storeys that new elements may be placed in.
    pub storeys: Vec<BaseStorey>,
}

/// Relationships an appending writer leaves to its caller, who merges them
/// into the file's existing relationships (see [`Writer::take_relations`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Relations {
    /// `IfcRelContainedInSpatialStructure`: (structure, elements).
    pub contained: Vec<(Id, Vec<Id>)>,
    /// `IfcRelAggregates`: (whole, parts).
    pub aggregates: Vec<(Id, Vec<Id>)>,
    /// `IfcRelDefinesByType`: (type, occurrences).
    pub types: Vec<(Id, Vec<Id>)>,
    /// `IfcRelAssociatesMaterial`: (material, objects).
    pub materials: Vec<(Id, Vec<Id>)>,
}

/// The streaming writer.
pub struct Writer<W: Write> {
    w: BufWriter<W>,
    opts: Options,
    next: Id,
    counter: u64,
    oh: Id,
    body: Id,
    wcs: Id,
    p2d: Id,
    dir_x: Id,
    dir_z: Id,
    project: Id,
    site: Id,
    building: Id,
    building_pl: Id,
    building_frame: Placement,
    storeys: Vec<Storey>,
    building_elements: Vec<Id>,
    building_spaces: Vec<Id>,
    /// material → (colour, associated objects)
    materials: HashMap<Id, (Option<Rgba>, Vec<Id>)>,
    /// type → (entity name, occurrences)
    types: HashMap<Id, (&'static str, Vec<Id>)>,
    items: HashMap<Id, Kind>,
    styled: HashSet<Id>,
    styles: HashMap<[u64; 4], Id>,
    elements: HashSet<Id>,
    /// element → (container placement, its world placement), for openings
    el_parent: HashMap<Id, (Id, Placement)>,
    /// Appending to an existing file: ids below this one belong to it.
    first_id: Option<Id>,
    openings: HashSet<Id>,
    warned: HashSet<String>,
    last_guid: String,
    /// GlobalIds written so far (each must be unique in the file).
    guids: HashSet<String>,
    /// GlobalIds already in the file appended to (see [`Writer::set_guid_check`]).
    guid_taken: Option<GuidCheck>,
    /// What objects of the file appended to are (see [`Writer::set_external_check`]).
    external_check: Option<ExternalCheck>,
    summary: Summary,
}

/// Tells whether a GlobalId is already used by the file a writer appends to.
pub type GuidCheck = Box<dyn Fn(&str) -> bool + Send + Sync>;

/// What an id of the file appended to is used as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// The type object of an element (`IfcTypeObject`).
    Type,
    /// A material (`IfcMaterial`, a layer set, ...).
    Material,
    /// The object a property or quantity set is attached to.
    Target,
}

/// Checks that an id of the file a writer appends to exists and can be used
/// in a [`Role`]; `Err` says why not.
pub type ExternalCheck = Box<dyn Fn(Id, Role) -> std::result::Result<(), String> + Send + Sync>;

impl Writer<File> {
    /// Create `path` and write the header and project structure.
    pub fn create(path: impl AsRef<Path>, mut opts: Options) -> Result<Writer<File>> {
        let p = path.as_ref();
        if opts.file_name.is_empty() {
            opts.file_name = p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        }
        let f = File::create(p).map_err(|e| Error(format!("cannot create {}: {e}", p.display())))?;
        Writer::new(f, opts)
    }
}

impl<W: Write> Writer<W> {
    /// Start writing to `out`: header, units, contexts, project, site and building.
    pub fn new(out: W, opts: Options) -> Result<Writer<W>> {
        let mut w = Writer::new_raw(out, opts);
        w.start()?;
        Ok(w)
    }

    fn new_raw(out: W, opts: Options) -> Writer<W> {
        Writer {
            w: BufWriter::with_capacity(1 << 20, out),
            opts,
            next: 1,
            counter: 0,
            oh: 0,
            body: 0,
            wcs: 0,
            p2d: 0,
            dir_x: 0,
            dir_z: 0,
            project: 0,
            site: 0,
            building: 0,
            building_pl: 0,
            building_frame: Placement::default(),
            storeys: Vec::new(),
            building_elements: Vec::new(),
            building_spaces: Vec::new(),
            materials: HashMap::new(),
            types: HashMap::new(),
            items: HashMap::new(),
            styled: HashSet::new(),
            styles: HashMap::new(),
            elements: HashSet::new(),
            el_parent: HashMap::new(),
            first_id: None,
            openings: HashSet::new(),
            warned: HashSet::new(),
            last_guid: String::new(),
            guids: HashSet::new(),
            guid_taken: None,
            external_check: None,
            summary: Summary::default(),
        }
    }

    /// Append to an existing file instead of starting one: entities are
    /// numbered from `base.next_id` and written to `out` as bare `#id=...;`
    /// lines (no header, no project structure). Storeys, materials and types
    /// of the file may be used by id, and property sets may target any of
    /// its objects. Relationships are not written: [`Writer::take_relations`]
    /// hands them over so that the caller can merge them into the file's own.
    /// Lengths are in `opts.length_unit`, which must be the file's unit, and
    /// placements are local to the element's storey (or the building): the
    /// storey's own placement is not undone, so models placed at survey
    /// coordinates or rotated to true north are edited in their own frame.
    pub fn append(out: W, opts: Options, base: &Base) -> Result<Writer<W>> {
        let mut w = Writer::new_raw(out, opts);
        w.next = base.next_id.max(1);
        w.first_id = Some(w.next);
        w.project = base.project;
        w.site = base.site.unwrap_or(0);
        w.building = base.building.unwrap_or(0);
        w.building_pl = base.building_placement.unwrap_or(0);
        w.body = base.body_context;
        for s in &base.storeys {
            w.storeys.push(Storey { id: s.id, placement: s.placement, frame: Placement::default(), elements: vec![], spaces: vec![], existing: true });
        }
        match base.owner_history {
            Some(oh) => w.oh = oh,
            None => w.owner_history(w.opts.timestamp.unwrap_or_else(now))?,
        }
        w.shared_geometry()?;
        Ok(w)
    }

    /// Whether `id` belongs to the file this writer appends to; an error when
    /// it does but cannot be used as `role` (see [`Writer::set_external_check`]).
    fn external(&self, id: Id, role: Role) -> Result<bool> {
        if !self.first_id.is_some_and(|f| id < f && id > 0) {
            return Ok(false);
        }
        if let Some(check) = &self.external_check {
            check(id, role).map_err(Error)?;
        }
        Ok(true)
    }

    /// How to tell what the objects of the file appended to are: types,
    /// materials and property set targets given by id are checked with it
    /// before anything is written. Without it, any id below the first new
    /// one is accepted.
    pub fn set_external_check(&mut self, check: ExternalCheck) {
        self.external_check = Some(check);
    }

    /// Property and quantity sets that cannot be written (bad value types,
    /// non-finite quantities): refused before anything is written.
    fn check_sets(psets: &[PropertySet], quantities: &[QuantitySet]) -> Result<()> {
        for p in psets {
            for (name, v) in &p.properties {
                v.step().map_err(|e| Error(format!("property {name:?} of {:?}: {}", p.name, e.0)))?;
            }
        }
        for q in quantities {
            for (name, _, v) in &q.quantities {
                if !v.is_finite() {
                    bail!("quantity {name:?} is not finite");
                }
            }
        }
        Ok(())
    }

    /// Output schema.
    pub fn schema(&self) -> Schema {
        self.opts.schema
    }

    /// The options this writer was created with.
    pub fn options(&self) -> &Options {
        &self.opts
    }

    fn ifc4(&self) -> bool {
        self.opts.schema == Schema::Ifc4
    }

    /// Write `#id=body;` and return the id.
    fn e(&mut self, body: &str) -> Result<Id> {
        let id = self.next;
        self.next += 1;
        writeln!(self.w, "#{id}={body};")?;
        Ok(id)
    }

    /// A fresh GlobalId (seeded or random), never one used before in the file.
    fn new_guid(&mut self) -> String {
        loop {
            self.counter += 1;
            let g = match &self.opts.seed {
                Some(s) => guid::from_key(&format!("{s}/{}", self.counter)),
                None => guid::new(),
            };
            if !self.guid_used(&g) {
                self.guids.insert(g.clone());
                return g;
            }
        }
    }

    fn guid_used(&self, g: &str) -> bool {
        self.guids.contains(g) || self.guid_taken.as_ref().is_some_and(|f| f(g))
    }

    /// GlobalIds of the file this writer appends to: `taken(guid)` says
    /// whether it is in use there, so that new objects cannot repeat one.
    pub fn set_guid_check(&mut self, taken: GuidCheck) {
        self.guid_taken = Some(taken);
    }

    /// GlobalId from an explicit guid (22-char IFC form or UUID), a stable key, or a fresh one.
    /// A GlobalId the file already uses is an error (GlobalIds are unique in a file).
    /// Callers check before writing anything, so a refused request leaves no trace.
    fn guid_for(&mut self, guid: Option<&str>, key: Option<&str>) -> Result<String> {
        match self.check_guid(guid, key)? {
            Some(g) => {
                self.guids.insert(g.clone());
                Ok(g)
            }
            None => Ok(self.new_guid()),
        }
    }

    /// Check an explicit `guid` / `key` without using it: the GlobalId it
    /// gives (`None` when both are absent, i.e. a fresh one), or an error
    /// when it is invalid or already used in the file.
    pub fn check_guid(&self, guid: Option<&str>, key: Option<&str>) -> Result<Option<String>> {
        let g = match (guid, key) {
            (Some(g), _) if guid::is_valid(g) => g.to_string(),
            (Some(g), _) => match guid::parse_uuid(g) {
                Some(u) => guid::compress(u),
                None => bail!("invalid GlobalId {g:?} (expected 22 IFC base-64 characters or a UUID)"),
            },
            (None, Some(k)) => guid::from_key(k),
            (None, None) => return Ok(None),
        };
        if self.guid_used(&g) {
            match guid {
                Some(x) => bail!("duplicate GlobalId {g:?} (from guid {x:?}): it is already used in this file; GlobalIds must be unique"),
                None => bail!("duplicate GlobalId {g:?} (from key {:?}): the key was already used in this file; keys and GlobalIds must be unique", key.unwrap_or_default()),
            }
        }
        Ok(Some(g))
    }

    fn warn(&mut self, msg: String) {
        if self.warned.insert(msg.clone()) && self.summary.warnings.len() < 200 {
            self.summary.warnings.push(msg);
        }
    }

    fn start(&mut self) -> Result<()> {
        let ts = self.opts.timestamp.unwrap_or_else(now);
        let o = self.opts.clone();
        let view = if self.ifc4() { "ReferenceView_V1.2" } else { "CoordinationView_V2.0" };
        let pre = format!("ifcnext-write {}", env!("CARGO_PKG_VERSION"));
        write!(
            self.w,
            "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('ViewDefinition [{view}]'),'2;1');\nFILE_NAME({},{},({}),({}),{},{},'');\nFILE_SCHEMA(('{}'));\nENDSEC;\nDATA;\n",
            step::string(&o.file_name),
            step::string(&step::timestamp(ts)),
            step::string(&o.author),
            step::string(&o.organization),
            step::string(&pre),
            step::string(format!("{} {}", o.application, o.application_version).trim()),
            o.schema.name(),
        )?;
        self.owner_history(ts)?;
        // units
        let mut units = vec![];
        let (prefix, conv) = match o.length_unit {
            LengthUnit::Metre => ("$", None),
            LengthUnit::Centimetre => (".CENTI.", None),
            LengthUnit::Millimetre => (".MILLI.", None),
            LengthUnit::Foot => ("$", Some(("FOOT", 0.3048))),
            LengthUnit::Inch => ("$", Some(("INCH", 0.0254))),
        };
        let si_len = self.e(&format!("IFCSIUNIT(*,.LENGTHUNIT.,{prefix},.METRE.)"))?;
        match conv {
            None => units.push(si_len),
            Some((name, f)) => {
                let dims = self.e("IFCDIMENSIONALEXPONENTS(1,0,0,0,0,0,0)")?;
                let mwu = self.e(&format!("IFCMEASUREWITHUNIT(IFCLENGTHMEASURE({}),#{si_len})", step::real(f)))?;
                units.push(self.e(&format!("IFCCONVERSIONBASEDUNIT(#{dims},.LENGTHUNIT.,'{name}',#{mwu})"))?);
            }
        }
        units.push(self.e("IFCSIUNIT(*,.AREAUNIT.,$,.SQUARE_METRE.)")?);
        units.push(self.e("IFCSIUNIT(*,.VOLUMEUNIT.,$,.CUBIC_METRE.)")?);
        units.push(self.e("IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.)")?);
        units.push(self.e("IFCSIUNIT(*,.MASSUNIT.,.KILO.,.GRAM.)")?);
        units.push(self.e("IFCSIUNIT(*,.TIMEUNIT.,$,.SECOND.)")?);
        let ua = self.e(&format!("IFCUNITASSIGNMENT({})", step::refs(&units)))?;
        self.shared_geometry()?;
        let north = self.e("IFCDIRECTION((0.,1.))")?;
        let precision = 1e-5 / o.length_unit.metres();
        let ctx = self.e(&format!("IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,{},#{},#{north})", step::real(precision), self.wcs))?;
        self.body = self.e(&format!("IFCGEOMETRICREPRESENTATIONSUBCONTEXT('Body','Model',*,*,*,*,#{ctx},$,.MODEL_VIEW.,$)"))?;
        // project, site, building
        let key = o.project_key.clone();
        let g = self.guid_for(None, key.as_deref().map(|k| format!("{k}/project")).as_deref())?;
        self.project = self.e(&format!("IFCPROJECT('{g}',#{},{},$,$,$,$,(#{ctx}),#{ua})", self.oh, step::string(&o.project)))?;
        let site_pl = self.e(&format!("IFCLOCALPLACEMENT($,#{})", self.wcs))?;
        let g = self.guid_for(None, key.as_deref().map(|k| format!("{k}/site")).as_deref())?;
        self.site = self.e(&format!("IFCSITE('{g}',#{},{},$,$,#{site_pl},$,$,.ELEMENT.,$,$,$,$,$)", self.oh, step::string(&o.site)))?;
        self.building_pl = self.e(&format!("IFCLOCALPLACEMENT(#{site_pl},#{})", self.wcs))?;
        let g = self.guid_for(None, key.as_deref().map(|k| format!("{k}/building")).as_deref())?;
        self.building = self.e(&format!("IFCBUILDING('{g}',#{},{},$,$,#{},$,$,.ELEMENT.,$,$,$)", self.oh, step::string(&o.building), self.building_pl))?;
        Ok(())
    }

    /// Shared origin, axes and 2D placement used by geometry.
    fn shared_geometry(&mut self) -> Result<()> {
        let origin = self.e("IFCCARTESIANPOINT((0.,0.,0.))")?;
        self.dir_z = self.e("IFCDIRECTION((0.,0.,1.))")?;
        self.dir_x = self.e("IFCDIRECTION((1.,0.,0.))")?;
        self.wcs = self.e(&format!("IFCAXIS2PLACEMENT3D(#{origin},#{},#{})", self.dir_z, self.dir_x))?;
        let o2 = self.e("IFCCARTESIANPOINT((0.,0.))")?;
        self.p2d = self.e(&format!("IFCAXIS2PLACEMENT2D(#{o2},$)"))?;
        Ok(())
    }

    /// Owner history (mandatory in IFC2X3).
    fn owner_history(&mut self, ts: i64) -> Result<()> {
        let o = self.opts.clone();
        let author = if o.author.is_empty() { "Unknown" } else { &o.author };
        let org = if o.organization.is_empty() { "Unknown" } else { &o.organization };
        let person = self.e(&format!("IFCPERSON($,{},$,$,$,$,$,$)", step::string(author)))?;
        let orgn = self.e(&format!("IFCORGANIZATION($,{},$,$,$)", step::string(org)))?;
        let pao = self.e(&format!("IFCPERSONANDORGANIZATION(#{person},#{orgn},$)"))?;
        let app = self.e(&format!(
            "IFCAPPLICATION(#{orgn},{},{},{})",
            step::string(&o.application_version),
            step::string(&o.application),
            step::string(&o.application.replace(' ', ""))
        ))?;
        self.oh = self.e(&format!("IFCOWNERHISTORY(#{pao},#{app},$,.ADDED.,{ts},#{pao},#{app},{ts})"))?;
        Ok(())
    }

    fn point(&mut self, p: [f64; 3]) -> Result<Id> {
        self.e(&format!("IFCCARTESIANPOINT({})", step::reals(&p)))
    }

    fn direction(&mut self, d: [f64; 3]) -> Result<Id> {
        if d == [0.0, 0.0, 1.0] {
            return Ok(self.dir_z);
        }
        if d == [1.0, 0.0, 0.0] {
            return Ok(self.dir_x);
        }
        self.e(&format!("IFCDIRECTION({})", step::reals(&d)))
    }

    /// `IfcAxis2Placement3D` (shared world placement when identity).
    fn axis3(&mut self, p: &Placement) -> Result<Id> {
        let (x, z) = p.axes()?;
        if p.origin == [0.0; 3] && (z[2] - 1.0).abs() < 1e-12 && (x[0] - 1.0).abs() < 1e-12 {
            return Ok(self.wcs);
        }
        let o = self.point(p.origin)?;
        let (zi, xi) = if (z[2] - 1.0).abs() < 1e-12 && (x[0] - 1.0).abs() < 1e-12 { (self.dir_z, self.dir_x) } else { (self.direction(z)?, self.direction(x)?) };
        self.e(&format!("IFCAXIS2PLACEMENT3D(#{o},#{zi},#{xi})"))
    }

    fn style(&mut self, c: Rgba) -> Result<Id> {
        let c = c.map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 1.0 });
        let key = c.map(f64::to_bits);
        if let Some(&s) = self.styles.get(&key) {
            return Ok(s);
        }
        let rgb = self.e(&format!("IFCCOLOURRGB($,{},{},{})", step::real(c[0]), step::real(c[1]), step::real(c[2])))?;
        let rendering = self.e(&format!("IFCSURFACESTYLERENDERING(#{rgb},{},$,$,$,$,$,$,.NOTDEFINED.)", step::real(1.0 - c[3])))?;
        let side = if c[3] < 1.0 { ".BOTH." } else { ".POSITIVE." };
        let ss = self.e(&format!("IFCSURFACESTYLE($,{side},(#{rendering}))"))?;
        // IFC2X3 wraps styles in IfcPresentationStyleAssignment
        let s = if self.ifc4() { ss } else { self.e(&format!("IFCPRESENTATIONSTYLEASSIGNMENT((#{ss}))"))? };
        self.styles.insert(key, s);
        Ok(s)
    }

    fn style_item(&mut self, item: Id, c: Rgba) -> Result<()> {
        if self.styled.insert(item) {
            let s = self.style(c)?;
            self.e(&format!("IFCSTYLEDITEM(#{item},(#{s}),$)"))?;
        }
        Ok(())
    }

    // ------------------------------------------------------------ structure

    /// Add a storey (its placement is at Z = elevation).
    pub fn add_storey(&mut self, s: &StoreyDef) -> Result<Id> {
        if !s.elevation.is_finite() {
            bail!("storey elevation is not finite");
        }
        if self.building_pl == 0 {
            bail!("the file has no building to add a storey to");
        }
        let local = Placement::at([0.0, 0.0, s.elevation]);
        let frame = self.building_frame.compose(&local)?;
        Self::check_sets(&s.psets, &[])?;
        let g = self.guid_for(s.guid.as_deref(), s.key.as_deref())?;
        let ax = self.axis3(&local)?;
        let pl = self.e(&format!("IFCLOCALPLACEMENT(#{},#{ax})", self.building_pl))?;
        let id = self.e(&format!(
            "IFCBUILDINGSTOREY('{g}',#{},{},$,$,#{pl},$,{},.ELEMENT.,{})",
            self.oh,
            step::string(&s.name),
            step::opt_string(s.long_name.as_deref()),
            step::real(s.elevation)
        ))?;
        self.storeys.push(Storey { id, placement: pl, frame, elements: vec![], spaces: vec![], existing: false });
        self.summary.storeys += 1;
        for p in &s.psets {
            self.add_pset(id, p)?;
        }
        Ok(id)
    }

    /// Add a material, optionally coloured (the colour is used for elements
    /// associated with it whose geometry has no colour of its own).
    pub fn add_material(&mut self, name: &str, color: Option<Rgba>, category: Option<&str>) -> Result<Id> {
        let id = if self.ifc4() {
            self.e(&format!("IFCMATERIAL({},$,{})", step::string(name), step::opt_string(category)))?
        } else {
            self.e(&format!("IFCMATERIAL({})", step::string(name)))?
        };
        if let Some(c) = color {
            let s = self.style(c)?;
            let si = self.e(&format!("IFCSTYLEDITEM($,(#{s}),$)"))?;
            let sr = self.e(&format!("IFCSTYLEDREPRESENTATION(#{},$,$,(#{si}))", self.body))?;
            self.e(&format!("IFCMATERIALDEFINITIONREPRESENTATION($,$,(#{sr}),#{id})"))?;
        }
        self.materials.insert(id, (color, vec![]));
        self.summary.materials += 1;
        Ok(id)
    }

    /// Add an element type. Property sets are attached to the type and
    /// inherited by its occurrences.
    pub fn add_type(&mut self, t: &TypeDef) -> Result<Id> {
        let mut class = t.class.trim().to_string();
        for suffix in ["Type", "TYPE", "type", "Style", "STYLE"] {
            if class.len() > 3 + suffix.len() && class.ends_with(suffix) {
                class.truncate(class.len() - suffix.len());
                break;
            }
        }
        let (mut def, known) = schema::resolve(&class, self.opts.schema);
        if !known {
            self.warn(format!("unknown class {:?}: written as a building element proxy type", t.class));
        }
        if def.ty.is_none() {
            self.warn(format!("{} has no type entity in {}: written as IfcBuildingElementProxyType", t.class, self.opts.schema.name()));
            def = schema::resolve("IfcBuildingElementProxy", self.opts.schema).0;
        }
        let (ent, slots) = def.ty.expect("proxy has a type");
        // checked before anything is written, and before the GlobalId is
        // taken: a refused request can be repeated with the same key
        if let Some(m) = t.material {
            if !self.materials.contains_key(&m) && !self.external(m, Role::Material)? {
                bail!("#{m} is not a material added to this writer");
            }
        }
        Self::check_sets(&t.psets, &[])?;
        let g = self.guid_for(t.guid.as_deref(), t.key.as_deref())?;
        let mut psets = vec![];
        for p in &t.psets {
            if let Some(id) = self.pset_entity(p)? {
                psets.push(id);
            }
        }
        let mut s = format!(
            "{ent}('{g}',#{},{},{},$,{},$,{}",
            self.oh,
            step::opt_string(t.name.as_deref()),
            step::opt_string(t.description.as_deref()),
            if psets.is_empty() { "$".into() } else { step::refs(&psets) },
            step::opt_string(t.tag.as_deref())
        );
        for slot in slots {
            s.push(',');
            s.push_str(&match slot {
                schema::Slot::ElemType => step::opt_string(t.element_type.as_deref()),
                schema::Slot::Pt => step::enumeration(t.predefined_type.as_deref().unwrap_or("NOTDEFINED")),
                schema::Slot::Lit(l) => l.to_string(),
                _ => "$".into(),
            });
        }
        s.push(')');
        let id = self.e(&s)?;
        self.types.insert(id, (ent, vec![]));
        if let Some(m) = t.material {
            self.associate_material(m, id)?;
        }
        self.summary.types += 1;
        self.summary.psets += psets.len() as u64;
        Ok(id)
    }

    fn associate_material(&mut self, m: Id, obj: Id) -> Result<()> {
        if !self.materials.contains_key(&m) && self.external(m, Role::Material)? {
            self.materials.insert(m, (None, vec![]));
        }
        match self.materials.get_mut(&m) {
            Some(e) => {
                e.1.push(obj);
                Ok(())
            }
            None => bail!("#{m} is not a material added to this writer"),
        }
    }

    // ------------------------------------------------------------ geometry

    /// Add a triangle mesh; returns the geometry item to pass in
    /// [`ElementDef::items`]. An item may be shared by several elements.
    pub fn add_mesh(&mut self, m: &Mesh) -> Result<Id> {
        if !m.positions.len().is_multiple_of(3) {
            bail!("mesh positions length {} is not a multiple of 3", m.positions.len());
        }
        if !m.indices.len().is_multiple_of(3) {
            bail!("mesh indices length {} is not a multiple of 3", m.indices.len());
        }
        let nv = m.positions.len() / 3;
        if let Some(bad) = m.indices.iter().find(|&&i| i as usize >= nv) {
            bail!("mesh index {bad} out of range ({nv} vertices)");
        }
        if let Some(i) = m.positions.iter().position(|v| !v.is_finite()) {
            bail!("mesh vertex {} is not finite", i / 3);
        }
        let tris: Vec<[u32; 3]> = m.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2]).collect();
        let dropped = m.indices.len() / 3 - tris.len();
        if dropped > 0 {
            self.warn("degenerate triangles (repeated vertex) were dropped".into());
        }
        if tris.is_empty() {
            bail!("mesh has no triangles");
        }
        // keep only used vertices, renumbered in first-use order
        let mut remap = vec![u32::MAX; nv];
        let mut used: Vec<u32> = Vec::new();
        let tris: Vec<[u32; 3]> = tris
            .iter()
            .map(|t| {
                t.map(|i| {
                    if remap[i as usize] == u32::MAX {
                        remap[i as usize] = used.len() as u32;
                        used.push(i);
                    }
                    remap[i as usize]
                })
            })
            .collect();
        let closed = is_closed(&tris);
        let p = |i: u32| [m.positions[i as usize * 3], m.positions[i as usize * 3 + 1], m.positions[i as usize * 3 + 2]];
        let (id, kind) = if self.ifc4() {
            let mut s = String::with_capacity(used.len() * 40 + 32);
            s.push_str("IFCCARTESIANPOINTLIST3D((");
            for (k, &i) in used.iter().enumerate() {
                if k > 0 {
                    s.push(',');
                }
                s.push_str(&step::reals(&p(i)));
            }
            s.push_str("))");
            let pl = self.e(&s)?;
            let mut s = String::with_capacity(tris.len() * 20 + 64);
            let _ = write!(s, "IFCTRIANGULATEDFACESET(#{pl},$,{},(", if closed { ".T." } else { ".F." });
            for (k, t) in tris.iter().enumerate() {
                if k > 0 {
                    s.push(',');
                }
                let _ = write!(s, "({},{},{})", t[0] + 1, t[1] + 1, t[2] + 1);
            }
            s.push_str("),$)");
            (self.e(&s)?, Kind::Tessellation)
        } else {
            let mut pts = Vec::with_capacity(used.len());
            for &i in &used {
                pts.push(self.point(p(i))?);
            }
            let mut faces = Vec::with_capacity(tris.len());
            for t in &tris {
                let lp = self.e(&format!("IFCPOLYLOOP((#{},#{},#{}))", pts[t[0] as usize], pts[t[1] as usize], pts[t[2] as usize]))?;
                let b = self.e(&format!("IFCFACEOUTERBOUND(#{lp},.T.)"))?;
                faces.push(self.e(&format!("IFCFACE((#{b}))"))?);
            }
            if closed {
                let sh = self.e(&format!("IFCCLOSEDSHELL({})", step::refs(&faces)))?;
                (self.e(&format!("IFCFACETEDBREP(#{sh})"))?, Kind::Brep)
            } else {
                let sh = self.e(&format!("IFCOPENSHELL({})", step::refs(&faces)))?;
                (self.e(&format!("IFCSHELLBASEDSURFACEMODEL((#{sh}))"))?, Kind::Surface)
            }
        };
        self.items.insert(id, kind);
        self.summary.items += 1;
        self.summary.triangles += tris.len() as u64;
        if let Some(c) = m.color {
            self.style_item(id, c)?;
        }
        Ok(id)
    }

    fn polyline(&mut self, pts: &[[f64; 2]]) -> Result<Id> {
        if pts.len() < 3 {
            bail!("a profile polygon needs at least 3 points");
        }
        if pts.iter().flatten().any(|v| !v.is_finite()) {
            bail!("profile point is not finite");
        }
        let mut ids = Vec::with_capacity(pts.len() + 1);
        for p in pts {
            ids.push(self.e(&format!("IFCCARTESIANPOINT({})", step::reals(p)))?);
        }
        ids.push(ids[0]);
        self.e(&format!("IFCPOLYLINE({})", step::refs(&ids)))
    }

    /// Add a profile extrusion; returns the geometry item.
    pub fn add_extrusion(&mut self, x: &Extrusion) -> Result<Id> {
        if !(x.depth > 0.0 && x.depth.is_finite()) {
            bail!("extrusion depth must be positive");
        }
        let profile = match &x.profile {
            Profile::Rectangle { x: a, y: b } => {
                if !(*a > 0.0 && *b > 0.0 && a.is_finite() && b.is_finite()) {
                    bail!("rectangle profile sizes must be positive");
                }
                self.e(&format!("IFCRECTANGLEPROFILEDEF(.AREA.,$,#{},{},{})", self.p2d, step::real(*a), step::real(*b)))?
            }
            Profile::Circle { radius } => {
                if !(*radius > 0.0 && radius.is_finite()) {
                    bail!("circle profile radius must be positive");
                }
                self.e(&format!("IFCCIRCLEPROFILEDEF(.AREA.,$,#{},{})", self.p2d, step::real(*radius)))?
            }
            Profile::Polygon { outer, holes } => {
                let o = self.polyline(outer)?;
                if holes.is_empty() {
                    self.e(&format!("IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#{o})"))?
                } else {
                    let mut hs = vec![];
                    for h in holes {
                        hs.push(self.polyline(h)?);
                    }
                    self.e(&format!("IFCARBITRARYPROFILEDEFWITHVOIDS(.AREA.,$,#{o},{})", step::refs(&hs)))?
                }
            }
        };
        let pos = self.axis3(&x.position)?;
        let d = norm(x.direction).ok_or_else(|| Error("extrusion direction is zero".into()))?;
        let d = self.direction(d)?;
        let id = self.e(&format!("IFCEXTRUDEDAREASOLID(#{profile},#{pos},#{d},{})", step::real(x.depth)))?;
        self.items.insert(id, Kind::Swept);
        self.summary.items += 1;
        if let Some(c) = x.color {
            self.style_item(id, c)?;
        }
        Ok(id)
    }

    // ------------------------------------------------------------ elements

    /// Add an element (or space). Returns its id, for [`Writer::add_pset`].
    pub fn add_element(&mut self, el: &ElementDef) -> Result<Id> {
        let space = schema::is_space(&el.class);
        // container placement
        let (parent_pl, frame) = match el.storey {
            Some(s) => match self.storeys.iter().find(|x| x.id == s) {
                Some(st) => (st.placement, st.frame),
                None => bail!("#{s} is not a storey added to this writer"),
            },
            None if self.building_pl == 0 => bail!("the file has no building: give the element a storey"),
            None => (self.building_pl, self.building_frame),
        };
        let new_type = match el.type_id {
            Some(t) if !self.types.contains_key(&t) => {
                if !self.external(t, Role::Type)? {
                    bail!("#{t} is not a type added to this writer");
                }
                Some(t)
            }
            _ => None,
        };
        let new_material = match el.material {
            Some(m) if !self.materials.contains_key(&m) => {
                if !self.external(m, Role::Material)? {
                    bail!("#{m} is not a material added to this writer");
                }
                Some(m)
            }
            _ => None,
        };
        self.item_kinds(&el.items)?;
        // placement relative to the container (appending: already local)
        let rel = if self.first_id.is_some() { el.placement } else { el.placement.relative_to(&frame)? };
        Self::check_sets(&el.psets, &el.quantities)?;
        // checked before anything is written (and the GlobalId taken last)
        let g = self.guid_for(el.guid.as_deref(), el.key.as_deref())?;
        if let Some(t) = new_type {
            self.types.insert(t, ("", vec![]));
        }
        if let Some(m) = new_material {
            self.materials.insert(m, (None, vec![]));
        }
        // colour items that have none
        let color = el.color.or_else(|| el.material.and_then(|m| self.materials.get(&m).and_then(|x| x.0)));
        if let Some(c) = color {
            for &i in &el.items {
                self.style_item(i, c)?;
            }
        }
        let ax = self.axis3(&rel)?;
        let pl = self.e(&format!("IFCLOCALPLACEMENT(#{parent_pl},#{ax})"))?;
        let shape = self.body_shape(&el.items)?;
        self.last_guid.clone_from(&g);
        let head = |ent: &str, ot: Option<&str>, oh: Id| {
            format!(
                "{ent}('{g}',#{oh},{},{},{},#{pl},{shape}",
                step::opt_string(el.name.as_deref()),
                step::opt_string(el.description.as_deref()),
                step::opt_string(ot),
            )
        };
        let id = if space {
            let mut s = head("IFCSPACE", el.object_type.as_deref(), self.oh);
            let _ = write!(s, ",{},.ELEMENT.,", step::opt_string(el.long_name.as_deref()));
            if self.ifc4() {
                s.push_str(&step::enumeration(el.predefined_type.as_deref().unwrap_or("NOTDEFINED")));
            } else {
                s.push_str(".INTERNAL.");
            }
            s.push_str(",$)");
            let id = self.e(&s)?;
            match el.storey.and_then(|st| self.storeys.iter_mut().find(|x| x.id == st)) {
                Some(st) => st.spaces.push(id),
                None => self.building_spaces.push(id),
            }
            self.summary.spaces += 1;
            id
        } else {
            let (def, known) = schema::resolve(&el.class, self.opts.schema);
            if !known {
                self.warn(format!("unknown class {:?}: written as IfcBuildingElementProxy (ObjectType keeps the class)", el.class));
            }
            let ot = if known { el.object_type.clone() } else { el.object_type.clone().or_else(|| Some(el.class.clone())) };
            let mut s = head(def.entity, ot.as_deref(), self.oh);
            s.push(',');
            s.push_str(&step::opt_string(el.tag.as_deref()));
            for slot in def.slots {
                s.push(',');
                s.push_str(&match slot {
                    schema::Slot::Pt => step::enumeration(if known { el.predefined_type.as_deref().unwrap_or("NOTDEFINED") } else { "NOTDEFINED" }),
                    schema::Slot::Height => el.overall_height.map(step::real).unwrap_or_else(|| "$".into()),
                    schema::Slot::Width => el.overall_width.map(step::real).unwrap_or_else(|| "$".into()),
                    schema::Slot::Lit(l) => l.to_string(),
                    _ => "$".into(),
                });
            }
            s.push(')');
            let id = self.e(&s)?;
            match el.storey.and_then(|st| self.storeys.iter_mut().find(|x| x.id == st)) {
                Some(st) => st.elements.push(id),
                None => self.building_elements.push(id),
            }
            self.summary.elements += 1;
            id
        };
        self.elements.insert(id);
        self.el_parent.insert(id, (parent_pl, frame));
        if let Some(t) = el.type_id {
            self.types.get_mut(&t).expect("checked").1.push(id);
        }
        if let Some(m) = el.material {
            self.associate_material(m, id)?;
        }
        for p in &el.psets {
            self.add_pset(id, p)?;
        }
        for q in &el.quantities {
            self.add_quantities(id, q)?;
        }
        Ok(id)
    }

    fn item_kinds(&self, items: &[Id]) -> Result<Vec<Kind>> {
        items
            .iter()
            .map(|i| self.items.get(i).copied().ok_or_else(|| Error(format!("#{i} is not a geometry item added to this writer"))))
            .collect()
    }

    /// `IfcProductDefinitionShape` with one 'Body' representation (or `$`).
    fn body_shape(&mut self, items: &[Id]) -> Result<String> {
        let kinds = self.item_kinds(items)?;
        if items.is_empty() {
            return Ok("$".to_string());
        }
        let rt = match (kinds.iter().all(|k| *k == kinds[0]), kinds[0]) {
            (true, Kind::Tessellation) => "Tessellation",
            (true, Kind::Brep) => "Brep",
            (true, Kind::Surface) => "SurfaceModel",
            (true, Kind::Swept) => "SweptSolid",
            (false, _) if kinds.iter().all(|k| matches!(k, Kind::Brep | Kind::Swept)) => "SolidModel",
            (false, _) if !kinds.contains(&Kind::Tessellation) => "SurfaceModel",
            _ => "Tessellation",
        };
        let rep = self.e(&format!("IFCSHAPEREPRESENTATION(#{},'Body','{rt}',{})", self.body, step::refs(items)))?;
        Ok(format!("#{}", self.e(&format!("IFCPRODUCTDEFINITIONSHAPE($,$,(#{rep}))"))?))
    }

    /// Cut an opening into `host` (an element added to this writer):
    /// `IfcOpeningElement` + `IfcRelVoidsElement`. Returns the opening id.
    pub fn add_opening(&mut self, host: Id, o: &OpeningDef) -> Result<Id> {
        let Some(&(parent_pl, frame)) = self.el_parent.get(&host) else {
            bail!("#{host} is not an element added to this writer")
        };
        if o.items.is_empty() {
            bail!("an opening needs geometry (the solid to cut)");
        }
        self.item_kinds(&o.items)?;
        let rel = if self.first_id.is_some() { o.placement } else { o.placement.relative_to(&frame)? };
        let g = self.guid_for(o.guid.as_deref(), o.key.as_deref())?;
        let shape = self.body_shape(&o.items)?;
        let ax = self.axis3(&rel)?;
        let pl = self.e(&format!("IFCLOCALPLACEMENT(#{parent_pl},#{ax})"))?;
        let tail = if self.ifc4() { ",$,.OPENING.)" } else { ",$)" };
        let id = self.e(&format!("IFCOPENINGELEMENT('{g}',#{},{},$,$,#{pl},{shape}{tail}", self.oh, step::opt_string(o.name.as_deref())))?;
        let g2 = self.new_guid();
        self.e(&format!("IFCRELVOIDSELEMENT('{g2}',#{},$,$,#{host},#{id})", self.oh))?;
        self.openings.insert(id);
        self.summary.openings += 1;
        Ok(id)
    }

    /// Fill an opening with an element (a door or window): `IfcRelFillsElement`.
    pub fn add_fill(&mut self, opening: Id, element: Id) -> Result<()> {
        if !self.openings.contains(&opening) {
            bail!("#{opening} is not an opening added to this writer");
        }
        if !self.elements.contains(&element) {
            bail!("#{element} is not an element added to this writer");
        }
        let g = self.new_guid();
        self.e(&format!("IFCRELFILLSELEMENT('{g}',#{},$,$,#{opening},#{element})", self.oh))?;
        Ok(())
    }

    fn check_target(&self, target: Id) -> Result<()> {
        if target != 0 && (self.elements.contains(&target) || self.storeys.iter().any(|s| s.id == target) || target == self.building || target == self.site || target == self.project || self.external(target, Role::Target)?) {
            Ok(())
        } else {
            bail!("#{target} is not an element, storey, building, site or project of this writer")
        }
    }

    /// Properties without the relationship; `None` for an empty set.
    fn pset_entity(&mut self, p: &PropertySet) -> Result<Option<Id>> {
        let mut props = Vec::with_capacity(p.properties.len());
        for (name, v) in &p.properties {
            let v = v.step()?;
            props.push(self.e(&format!("IFCPROPERTYSINGLEVALUE({},$,{v},$)", step::string(name)))?);
        }
        if props.is_empty() {
            return Ok(None);
        }
        let g = self.new_guid();
        Ok(Some(self.e(&format!("IFCPROPERTYSET('{g}',#{},{},$,{})", self.oh, step::string(&p.name), step::refs(&props)))?))
    }

    fn defines(&mut self, target: Id, def: Id) -> Result<()> {
        let g = self.new_guid();
        self.e(&format!("IFCRELDEFINESBYPROPERTIES('{g}',#{},$,$,(#{target}),#{def})", self.oh))?;
        Ok(())
    }

    /// Attach a property set to an element (or storey / building / site /
    /// project). Empty sets are skipped (`Ok(None)`).
    pub fn add_pset(&mut self, target: Id, p: &PropertySet) -> Result<Option<Id>> {
        self.check_target(target)?;
        Self::check_sets(std::slice::from_ref(p), &[])?;
        let Some(id) = self.pset_entity(p)? else { return Ok(None) };
        self.defines(target, id)?;
        self.summary.psets += 1;
        Ok(Some(id))
    }

    /// Attach a quantity set (`IfcElementQuantity`).
    pub fn add_quantities(&mut self, target: Id, q: &QuantitySet) -> Result<Option<Id>> {
        self.check_target(target)?;
        Self::check_sets(&[], std::slice::from_ref(q))?;
        let mut qs = Vec::with_capacity(q.quantities.len());
        for (name, kind, v) in &q.quantities {
            if !v.is_finite() {
                bail!("quantity {name:?} is not finite");
            }
            let tail = if self.ifc4() { ",$" } else { "" };
            qs.push(self.e(&format!("{}({},$,$,{}{tail})", kind.entity(), step::string(name), step::real(*v)))?);
        }
        if qs.is_empty() {
            return Ok(None);
        }
        let g = self.new_guid();
        let id = self.e(&format!("IFCELEMENTQUANTITY('{g}',#{},{},$,$,{})", self.oh, step::string(&q.name), step::refs(&qs)))?;
        self.defines(target, id)?;
        self.summary.psets += 1;
        Ok(Some(id))
    }

    /// GlobalId of the last element added.
    pub fn last_guid(&self) -> &str {
        &self.last_guid
    }

    /// Entities written so far.
    pub fn entities(&self) -> u64 {
        self.next - 1
    }

    /// Appending writers: the relationships gathered so far (they are then
    /// forgotten, so each one is handed over once), and the summary.
    pub fn take_relations(&mut self) -> Relations {
        let mut r = Relations::default();
        let new_storeys: Vec<Id> = self.storeys.iter().filter(|s| !s.existing).map(|s| s.id).collect();
        let mut sub = new_storeys;
        sub.append(&mut self.building_spaces);
        if !sub.is_empty() {
            r.aggregates.push((self.building, sub));
        }
        if !self.building_elements.is_empty() {
            r.contained.push((self.building, std::mem::take(&mut self.building_elements)));
        }
        for s in self.storeys.iter_mut() {
            s.existing = true;
            if !s.spaces.is_empty() {
                r.aggregates.push((s.id, std::mem::take(&mut s.spaces)));
            }
            if !s.elements.is_empty() {
                r.contained.push((s.id, std::mem::take(&mut s.elements)));
            }
        }
        let mut types: Vec<(Id, Vec<Id>)> = self.types.iter_mut().map(|(k, v)| (*k, std::mem::take(&mut v.1))).filter(|t| !t.1.is_empty()).collect();
        types.sort();
        r.types = types;
        let mut mats: Vec<(Id, Vec<Id>)> = self.materials.iter_mut().map(|(k, v)| (*k, std::mem::take(&mut v.1))).filter(|m| !m.1.is_empty()).collect();
        mats.sort();
        r.materials = mats;
        r
    }

    /// The summary so far (entities counts only what this writer added).
    pub fn summary(&self) -> Summary {
        let mut s = self.summary.clone();
        s.entities = self.next - self.first_id.unwrap_or(1);
        s
    }

    /// The `IfcOwnerHistory` of new entities.
    pub fn owner_history_id(&self) -> Id {
        self.oh
    }

    /// Next id this writer will use.
    pub fn next_id(&self) -> Id {
        self.next
    }

    /// Write the relationships, close the file and return the summary.
    pub fn finish(mut self) -> Result<Summary> {
        self.finish_rels()?;
        write!(self.w, "ENDSEC;\nEND-ISO-10303-21;\n")?;
        self.w.flush()?;
        let mut s = std::mem::take(&mut self.summary);
        s.entities = self.next - 1;
        Ok(s)
    }

    fn rel(&mut self, ent: &str, a: String, b: String) -> Result<()> {
        let g = self.new_guid();
        self.e(&format!("{ent}('{g}',#{},$,$,{a},{b})", self.oh))?;
        Ok(())
    }

    fn finish_rels(&mut self) -> Result<()> {
        let (project, site, building) = (self.project, self.site, self.building);
        self.rel("IFCRELAGGREGATES", format!("#{project}"), format!("(#{site})"))?;
        self.rel("IFCRELAGGREGATES", format!("#{site}"), format!("(#{building})"))?;
        let mut sub: Vec<Id> = self.storeys.iter().map(|s| s.id).collect();
        sub.extend(self.building_spaces.iter().copied());
        if !sub.is_empty() {
            self.rel("IFCRELAGGREGATES", format!("#{building}"), step::refs(&sub))?;
        }
        if !self.building_elements.is_empty() {
            let els = std::mem::take(&mut self.building_elements);
            self.rel("IFCRELCONTAINEDINSPATIALSTRUCTURE", step::refs(&els), format!("#{building}"))?;
        }
        let storeys = std::mem::take(&mut self.storeys);
        for s in &storeys {
            if !s.spaces.is_empty() {
                self.rel("IFCRELAGGREGATES", format!("#{}", s.id), step::refs(&s.spaces))?;
            }
            if !s.elements.is_empty() {
                self.rel("IFCRELCONTAINEDINSPATIALSTRUCTURE", step::refs(&s.elements), format!("#{}", s.id))?;
            }
        }
        let mut types: Vec<(Id, Vec<Id>)> = self.types.drain().map(|(k, v)| (k, v.1)).filter(|t| !t.1.is_empty()).collect();
        types.sort();
        for (t, occ) in types {
            self.rel("IFCRELDEFINESBYTYPE", step::refs(&occ), format!("#{t}"))?;
        }
        let mut mats: Vec<(Id, Vec<Id>)> = self.materials.drain().map(|(k, v)| (k, v.1)).filter(|m| !m.1.is_empty()).collect();
        mats.sort();
        for (m, objs) in mats {
            self.rel("IFCRELASSOCIATESMATERIAL", step::refs(&objs), format!("#{m}"))?;
        }
        Ok(())
    }
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

impl Writer<Vec<u8>> {
    /// Take what was written so far (appending writers write to memory).
    pub fn drain(&mut self) -> Result<Vec<u8>> {
        self.w.flush()?;
        Ok(std::mem::take(self.w.get_mut()))
    }
}

/// Every directed edge has its twin: the triangles bound a closed volume.
fn is_closed(tris: &[[u32; 3]]) -> bool {
    let mut edges: HashMap<(u32, u32), i32> = HashMap::with_capacity(tris.len() * 3);
    for t in tris {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let (k, d) = if a < b { ((a, b), 1) } else { ((b, a), -1) };
            *edges.entry(k).or_insert(0) += d;
        }
    }
    // each undirected edge must be used once in each direction
    let mut uses: HashMap<(u32, u32), u32> = HashMap::with_capacity(edges.len());
    for t in tris {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            *uses.entry((a.min(b), a.max(b))).or_insert(0) += 1;
        }
    }
    edges.values().all(|&d| d == 0) && uses.values().all(|&n| n == 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn cube() -> (Vec<f64>, Vec<u32>) {
        let p = vec![0., 0., 0., 1., 0., 0., 1., 1., 0., 0., 1., 0., 0., 0., 1., 1., 0., 1., 1., 1., 1., 0., 1., 1.];
        let i = vec![0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 1, 2, 6, 1, 6, 5, 2, 3, 7, 2, 7, 6, 3, 0, 4, 3, 4, 7];
        (p, i)
    }

    fn opts(schema: Schema) -> Options {
        Options { schema, timestamp: Some(1_798_761_600), seed: Some("test".into()), file_name: "t.ifc".into(), ..Options::default() }
    }

    fn write(schema: Schema, f: impl FnOnce(&mut Writer<&mut Vec<u8>>)) -> String {
        let mut buf = Vec::new();
        let mut w = Writer::new(&mut buf, opts(schema)).unwrap();
        f(&mut w);
        w.finish().unwrap();
        String::from_utf8(buf).unwrap()
    }

    #[test]
    fn header_and_structure() {
        let s = write(Schema::Ifc4, |_| {});
        assert!(s.starts_with("ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('ViewDefinition [ReferenceView_V1.2]'),'2;1');\nFILE_NAME('t.ifc','2027-01-01T00:00:00'"), "{s}");
        assert!(s.contains("FILE_SCHEMA(('IFC4'));"));
        assert!(s.contains("IFCPROJECT('"));
        assert!(s.contains("IFCSITE('"));
        assert!(s.contains("IFCBUILDING('"));
        assert!(s.ends_with("ENDSEC;\nEND-ISO-10303-21;\n"));
        assert_eq!(s.matches("IFCRELAGGREGATES").count(), 2);
        // deterministic with a seed
        assert_eq!(s, write(Schema::Ifc4, |_| {}));
    }

    #[test]
    fn closed_detection() {
        let (_, i) = cube();
        let t: Vec<[u32; 3]> = i.chunks(3).map(|c| [c[0], c[1], c[2]]).collect();
        assert!(is_closed(&t));
        assert!(!is_closed(&t[1..]));
    }

    #[test]
    fn element_with_everything_ifc4() {
        let s = write(Schema::Ifc4, |w| {
            let l = w.add_storey(&StoreyDef { name: "L1".into(), elevation: 3.0, ..Default::default() }).unwrap();
            let m = w.add_material("Concrete", Some([0.5, 0.5, 0.5, 1.0]), None).unwrap();
            let t = w.add_type(&TypeDef { class: "IfcWallType".into(), name: Some("WT".into()), predefined_type: Some("solidwall".into()), ..Default::default() }).unwrap();
            let (p, i) = cube();
            let mesh = w.add_mesh(&Mesh { positions: &p, indices: &i, color: None }).unwrap();
            let e = w
                .add_element(&ElementDef {
                    class: "IfcWall".into(),
                    name: Some("W'1".into()),
                    key: Some("k1".into()),
                    storey: Some(l),
                    placement: Placement::at([1.0, 2.0, 3.0]),
                    items: vec![mesh],
                    type_id: Some(t),
                    material: Some(m),
                    psets: vec![PropertySet { name: "Pset_WallCommon".into(), properties: vec![("IsExternal".into(), PropValue::Bool(true)), ("Width".into(), PropValue::Typed("IfcLengthMeasure".into(), Box::new(PropValue::Integer(2))))] }],
                    quantities: vec![QuantitySet { name: "Qto".into(), quantities: vec![("NetVolume".into(), QuantityKind::Volume, 1.0)] }],
                    ..Default::default()
                })
                .unwrap();
            assert!(e > mesh);
        });
        assert!(s.contains(&format!("IFCWALL('{}',", guid::from_key("k1"))), "{s}");
        assert!(s.contains(",'W''1',$,$,"));
        assert!(s.contains(",.NOTDEFINED.);"));
        assert!(s.contains("IFCWALLTYPE("));
        assert!(s.contains(",.SOLIDWALL.);"));
        assert!(s.contains("IFCTRIANGULATEDFACESET(#"));
        assert!(s.contains(",$,.T.,((1,2,3),"), "closed cube, vertices renumbered in first-use order");
        assert!(s.contains("IFCBOOLEAN(.T.)"));
        assert!(s.contains("IFCLENGTHMEASURE(2.)"));
        assert!(s.contains("IFCQUANTITYVOLUME('NetVolume',$,$,1.,$)"));
        // element placed relative to the storey at z=3
        assert!(s.contains("IFCCARTESIANPOINT((1.,2.,0.))"));
        assert!(s.contains("IFCRELDEFINESBYTYPE("));
        assert!(s.contains("IFCRELASSOCIATESMATERIAL("));
        assert!(s.contains("IFCRELCONTAINEDINSPATIALSTRUCTURE("));
        assert!(s.contains("'Body','Tessellation'"));
        // material colour styles the mesh
        assert!(s.contains("IFCSTYLEDITEM(#"));
    }

    #[test]
    fn ifc2x3_uses_breps_and_style_assignments() {
        let s = write(Schema::Ifc2x3, |w| {
            let (p, i) = cube();
            let closed = w.add_mesh(&Mesh { positions: &p, indices: &i, color: Some([1.0, 0.0, 0.0, 1.0]) }).unwrap();
            let open = w.add_mesh(&Mesh { positions: &p, indices: &i[..6], color: None }).unwrap();
            w.add_element(&ElementDef { class: "IfcDoor".into(), items: vec![closed], overall_height: Some(2.1), ..Default::default() }).unwrap();
            w.add_element(&ElementDef { class: "IfcWall".into(), items: vec![open], ..Default::default() }).unwrap();
            w.add_type(&TypeDef { class: "IfcDoor".into(), ..Default::default() }).unwrap();
            w.add_element(&ElementDef { class: "IfcQuantumThing".into(), ..Default::default() }).unwrap();
        });
        assert!(s.contains("FILE_SCHEMA(('IFC2X3'));"));
        assert!(s.contains("IFCFACETEDBREP(#"));
        assert!(s.contains("IFCSHELLBASEDSURFACEMODEL((#"));
        assert!(s.contains("IFCPRESENTATIONSTYLEASSIGNMENT((#"));
        assert!(s.contains(",2.1,$);"), "door height/width");
        assert!(s.contains("IFCDOORSTYLE("));
        assert!(s.contains("'IfcQuantumThing',#"), "unknown class kept in ObjectType");
        assert!(!s.contains("IFCTRIANGULATEDFACESET"));
        assert!(s.contains("IFCMATERIAL") || !s.contains("IFCMATERIAL("));
    }

    #[test]
    fn extrusions_and_units() {
        let mut buf = Vec::new();
        let mut w = Writer::new(&mut buf, Options { length_unit: LengthUnit::Foot, ..opts(Schema::Ifc4) }).unwrap();
        let a = w.add_extrusion(&Extrusion::rectangle(4.0, 0.5, 10.0)).unwrap();
        let b = w.add_extrusion(&Extrusion { profile: Profile::Circle { radius: 0.5 }, position: Placement::default(), direction: [0.0, 0.0, 2.0], depth: 3.0, color: None }).unwrap();
        let c = w
            .add_extrusion(&Extrusion {
                profile: Profile::Polygon { outer: vec![[0.0, 0.0], [4.0, 0.0], [4.0, 4.0]], holes: vec![vec![[1.0, 0.5], [2.0, 0.5], [2.0, 1.0]]] },
                position: Placement::default(),
                direction: [0.0, 0.0, 1.0],
                depth: 1.0,
                color: Some([0.0, 1.0, 0.0, 0.5]),
            })
            .unwrap();
        w.add_element(&ElementDef { class: "column".into(), items: vec![a, b, c], ..Default::default() }).unwrap();
        assert!(w.add_extrusion(&Extrusion::rectangle(0.0, 1.0, 1.0)).is_err());
        assert!(w.add_element(&ElementDef { class: "IfcWall".into(), items: vec![999_999], ..Default::default() }).is_err());
        assert!(w.add_element(&ElementDef { class: "IfcWall".into(), storey: Some(1), ..Default::default() }).is_err());
        let sum = w.finish().unwrap();
        let s = String::from_utf8(buf).unwrap();
        assert!(s.contains("IFCCONVERSIONBASEDUNIT(#"));
        assert!(s.contains("'FOOT'"));
        assert!(s.contains("IFCRECTANGLEPROFILEDEF(.AREA.,$,#"));
        assert!(s.contains("IFCARBITRARYPROFILEDEFWITHVOIDS("));
        assert!(s.contains("'Body','SweptSolid'"));
        assert!(s.contains("IFCSURFACESTYLERENDERING(#") && s.contains(",0.5,$,$,$,$,$,$,.NOTDEFINED.)"));
        assert_eq!(sum.elements, 1);
        assert_eq!(sum.items, 3);
    }

    #[test]
    fn mesh_validation() {
        let mut buf = Vec::new();
        let mut w = Writer::new(&mut buf, opts(Schema::Ifc4)).unwrap();
        assert!(w.add_mesh(&Mesh { positions: &[0.0; 4], indices: &[], color: None }).is_err());
        assert!(w.add_mesh(&Mesh { positions: &[0.0; 9], indices: &[0, 1, 5], color: None }).is_err());
        assert!(w.add_mesh(&Mesh { positions: &[0.0; 9], indices: &[0, 0, 1], color: None }).is_err());
        assert!(w.add_mesh(&Mesh { positions: &[0.0, 0.0, f64::NAN, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0], indices: &[0, 1, 2], color: None }).is_err());
        // unused vertices are dropped and indices renumbered
        let id = w.add_mesh(&Mesh { positions: &[9.0, 9.0, 9.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0], indices: &[1, 2, 3, 1, 1, 2], color: None }).unwrap();
        assert!(id > 0);
        let sum = w.finish().unwrap();
        assert_eq!(sum.warnings.len(), 1);
        let s = String::from_utf8(buf).unwrap();
        assert!(s.contains("IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(1.,0.,0.),(0.,1.,0.)))"), "{s}");
        assert!(s.contains("IFCTRIANGULATEDFACESET(#") && s.contains(",$,.F.,((1,2,3)),$)"));
    }

    #[test]
    fn placements() {
        let m = [0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 5.0, 6.0, 7.0, 1.0];
        let p = Placement::from_matrix(&m).unwrap();
        assert_eq!(p.origin, [5.0, 6.0, 7.0]);
        assert_eq!(p.x_axis, [0.0, 1.0, 0.0]);
        let mut scaled = m;
        scaled[0] = 2.0;
        assert!(Placement::from_matrix(&scaled).is_none());
        let mut mirrored = m;
        mirrored[10] = -1.0;
        assert!(Placement::from_matrix(&mirrored).is_none());
        assert!(Placement { z_axis: [0.0; 3], ..Placement::default() }.axes().is_err());
        let (x, _) = Placement { x_axis: [1.0, 0.0, 1.0], ..Placement::default() }.axes().unwrap();
        assert_eq!(x, [1.0, 0.0, 0.0]);
    }

    #[test]
    fn props_encoding() {
        assert_eq!(PropValue::text("a").step().unwrap(), "IFCLABEL('a')");
        assert_eq!(PropValue::text("x".repeat(300)).step().unwrap().get(..8), Some("IFCTEXT("));
        assert_eq!(PropValue::Integer(3).step().unwrap(), "IFCINTEGER(3)");
        assert_eq!(PropValue::Real(0.5).step().unwrap(), "IFCREAL(0.5)");
        assert_eq!(PropValue::Typed("IfcInteger".into(), Box::new(PropValue::Real(2.6))).step().unwrap(), "IFCINTEGER(3)");
        assert_eq!(PropValue::Typed("AreaMeasure".into(), Box::new(PropValue::Integer(2))).step().unwrap(), "IFCAREAMEASURE(2.)");
        assert_eq!(PropValue::Typed("IfcLogical".into(), Box::new(PropValue::Bool(false))).step().unwrap(), "IFCLOGICAL(.F.)");
        assert!(PropValue::Typed("bad type".into(), Box::new(PropValue::Bool(false))).step().is_err());
        assert_eq!(QuantityKind::guess("GrossFootprintArea"), QuantityKind::Area);
        assert_eq!(QuantityKind::guess("Height"), QuantityKind::Length);
        assert_eq!(QuantityKind::parse("IfcQuantityVolume"), Some(QuantityKind::Volume));
    }
}
