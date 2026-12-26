//! What callers hand the writer: options, geometry, property and quantity
//! sets, storeys, types, elements and openings, and what it reports back.

use crate::schema::tables::{self, Attr, Kind};
use crate::{step, LengthUnit, Placement, Result, Schema};

/// STEP instance id of a written entity.
pub type Id = u64;

/// RGBA colour, components in 0..1.
pub type Rgba = [f64; 4];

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
    /// Stable keys for project / site / building GlobalIds (see [`guid::from_key`](crate::guid::from_key)).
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
            PropValue::Real(r) if integer => format!("{:.0}", r.round() + 0.0),
            PropValue::Real(r) => step::real(*r),
            PropValue::Typed(_, v) => v.raw(integer),
        }
    }
    /// What kind of value this is, as [`expected_value`] names them.
    fn kind_name(&self) -> &'static str {
        match self {
            PropValue::Label(_) | PropValue::Text(_) => "a string",
            PropValue::Bool(_) => "true or false",
            PropValue::Integer(_) | PropValue::Real(_) => "a number",
            PropValue::Typed(_, v) => v.kind_name(),
        }
    }
    /// The value as the STEP parameter of the attribute `attr` of an entity.
    pub(crate) fn to_attribute(&self, attr: &Attr, schema: Schema) -> Result<String> {
        let name = attr.name;
        // {"type": "IfcAreaMeasure", "value": 1} for a plain attribute: the type must be its own
        let plain = match self {
            PropValue::Typed(ty, _) if attr.kind == Kind::Select => {
                if !crate::schema::is_member(schema.tables(), attr.ty.unwrap_or(""), &crate::schema::full_name(ty)) {
                    bail!("attribute {name} cannot be an {ty}");
                }
                return self.to_step_in(schema);
            }
            PropValue::Typed(ty, value) if attr.ty == Some(crate::schema::full_name(ty).as_str()) => value,
            PropValue::Typed(ty, _) => bail!("attribute {name} cannot be an {ty}"),
            _ => self,
        };
        let expected = match (attr.kind, plain) {
            (Kind::Text, PropValue::Label(s) | PropValue::Text(s)) => return Ok(step::string(s)),
            (Kind::Boolean | Kind::Logical, PropValue::Bool(_)) => return Ok(plain.raw(false)),
            (Kind::Integer, PropValue::Integer(i)) => return Ok(i.to_string()),
            (Kind::Real, PropValue::Integer(_) | PropValue::Real(_)) => {
                let number = if let PropValue::Real(r) = plain { *r } else { 1.0 };
                if !number.is_finite() {
                    bail!("attribute {name} is not finite");
                }
                if attr.ty.is_some_and(|ty| ty.starts_with("IFCPOSITIVE")) && matches!(plain, PropValue::Integer(..=0) | PropValue::Real(..=0.0)) {
                    bail!("attribute {name} must be greater than zero");
                }
                return Ok(plain.raw(false));
            }
            (Kind::Enumeration, PropValue::Label(s)) => {
                let value = crate::schema::enum_value(attr.ty.unwrap_or(""), s, schema);
                return match value {
                    Ok(value) => Ok(step::enumeration(&value)),
                    Err(values) => bail!("{s:?} is not a value of {name} (values: {})", values.join(", ")),
                };
            }
            (Kind::Text, _) => "a string",
            (Kind::Boolean | Kind::Logical, _) => "true or false",
            (Kind::Integer, _) => "a whole number",
            (Kind::Real, _) => "a number",
            (Kind::Enumeration, _) => "one of the names of its enumeration",
            (Kind::Select, _) => "a value with its type, such as {\"type\": \"IfcLengthMeasure\", \"value\": 1}",
            (Kind::Entity | Kind::Aggregate | Kind::Binary, _) => bail!("attribute {name} is a reference or a list: only plain values can be given"),
        };
        bail!("attribute {name} needs {expected}")
    }
    /// The value as a STEP parameter of an IFC4 file, e.g. `IFCLABEL('x')`.
    pub fn to_step(&self) -> Result<String> {
        self.to_step_in(Schema::Ifc4)
    }
    /// The value as a STEP parameter of a file of `schema`.
    pub fn to_step_in(&self, schema: Schema) -> Result<String> {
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
                if let Some(expected) = expected_value(&u, schema) {
                    if v.kind_name() != expected {
                        bail!("{t} needs {expected}, not {}", v.raw(false));
                    }
                }
                format!("{u}({})", v.raw(crate::schema::is_integer_in(&u, schema)))
            }
        })
    }
}

/// The kind of value the upper-case IFC type `ty` holds; `None` for a type
/// that is not a plain value or in no schema, whose value is written as given.
fn expected_value(ty: &str, schema: Schema) -> Option<&'static str> {
    let def = std::iter::once(schema.tables()).chain(tables::all()).find_map(|t| t.type_def(ty))?;
    match def.kind {
        Kind::Text => Some("a string"),
        Kind::Boolean | Kind::Logical => Some("true or false"),
        Kind::Real | Kind::Integer => Some("a number"),
        _ => None,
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
    /// Attributes only this class has, by name (`NominalDiameter`, `SteelGrade`,
    /// `OperationType`): plain values and enumeration values.
    pub attributes: Vec<(String, PropValue)>,
    /// GlobalId (22-character IFC form or UUID); generated when absent.
    pub guid: Option<String>,
    /// Stable key from which the GlobalId is derived when `guid` is absent.
    pub key: Option<String>,
    /// Material (from [`Writer::add_material`](crate::Writer::add_material)) associated with the type.
    pub material: Option<Id>,
    /// Property sets attached to the type and inherited by its occurrences.
    pub psets: Vec<PropertySet>,
}

/// An element occurrence (or an `IfcSpace`).
#[derive(Clone, Debug, Default)]
pub struct ElementDef {
    /// `IfcWall`, `IfcDoor`, ... (see [`schema::classes`](crate::schema::classes)); a class the schema
    /// does not have becomes its nearest supertype there, an unknown one `IfcBuildingElementProxy` with the class in ObjectType.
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
    /// Geometry items from [`Writer::add_mesh`](crate::Writer::add_mesh) / [`Writer::add_extrusion`](crate::Writer::add_extrusion).
    pub items: Vec<Id>,
    /// Element type (from [`Writer::add_type`](crate::Writer::add_type)).
    pub type_id: Option<Id>,
    /// Material (from [`Writer::add_material`](crate::Writer::add_material)).
    pub material: Option<Id>,
    /// Colour for items that have none (else the material colour).
    pub color: Option<Rgba>,
    /// Door / window OverallHeight, in the project length unit.
    pub overall_height: Option<f64>,
    /// Door / window OverallWidth, in the project length unit.
    pub overall_width: Option<f64>,
    /// Attributes only this class has, by name (`NominalDiameter`, `SteelGrade`,
    /// `OperationType`): plain values and enumeration values. IFC2X3 needs some
    /// for bars, meshes and tendons ([`schema::needs_attributes`](crate::schema::needs_attributes)).
    pub attributes: Vec<(String, PropValue)>,
    /// Property sets attached to the element.
    pub psets: Vec<PropertySet>,
    /// Quantity sets attached to the element.
    pub quantities: Vec<QuantitySet>,
}

/// An opening (`IfcOpeningElement`) that voids a host element, see
/// [`Writer::add_opening`](crate::Writer::add_opening). A door or window that fills it is linked with
/// [`Writer::add_fill`](crate::Writer::add_fill).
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

/// What [`Writer::finish`](crate::Writer::finish) reports.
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

/// An existing storey of the file a writer appends to.
#[derive(Clone, Debug)]
pub struct BaseStorey {
    /// The `IfcBuildingStorey`.
    pub id: Id,
    /// Its `IfcLocalPlacement`.
    pub placement: Id,
}

/// What a writer appending to an existing file needs to know about it
/// (see [`Writer::append`](crate::Writer::append)). Every id must exist in that file.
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
/// into the file's existing relationships (see [`Writer::take_relations`](crate::Writer::take_relations)).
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn props_encoding() {
        assert_eq!(PropValue::text("a").to_step().unwrap(), "IFCLABEL('a')");
        assert_eq!(PropValue::text("x".repeat(300)).to_step().unwrap().get(..8), Some("IFCTEXT("));
        assert_eq!(PropValue::Integer(3).to_step().unwrap(), "IFCINTEGER(3)");
        assert_eq!(PropValue::Real(0.5).to_step().unwrap(), "IFCREAL(0.5)");
        assert_eq!(PropValue::Typed("IfcInteger".into(), Box::new(PropValue::Real(2.6))).to_step().unwrap(), "IFCINTEGER(3)");
        assert_eq!(PropValue::Typed("AreaMeasure".into(), Box::new(PropValue::Integer(2))).to_step().unwrap(), "IFCAREAMEASURE(2.)");
        assert_eq!(PropValue::Typed("IfcLogical".into(), Box::new(PropValue::Bool(false))).to_step().unwrap(), "IFCLOGICAL(.F.)");
        assert!(PropValue::Typed("bad type".into(), Box::new(PropValue::Bool(false))).to_step().is_err());
        assert_eq!(QuantityKind::guess("GrossFootprintArea"), QuantityKind::Area);
        assert_eq!(QuantityKind::guess("Height"), QuantityKind::Length);
        assert_eq!(QuantityKind::parse("IfcQuantityVolume"), Some(QuantityKind::Volume));
    }
}
