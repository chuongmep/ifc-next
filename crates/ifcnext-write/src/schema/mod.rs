//! What the writer and the editor know about the IFC schemas: how each
//! element class and its type object are written, and the attributes of every
//! entity by name. Everything is derived from the complete tables of
//! IFC2X3, IFC4 and IFC4X3 in [`tables`]; no class is listed by hand.

pub mod tables;

use std::collections::HashMap;
use std::sync::OnceLock;
use tables::{Attr, Kind, Tables};

/// Output schema.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Schema {
    /// IFC4 (the default).
    #[default]
    Ifc4,
    /// IFC2X3.
    Ifc2x3,
    /// IFC4X3 (IFC 4.3 ADD2, ISO 16739-1:2024).
    Ifc4x3,
}

impl Schema {
    /// FILE_SCHEMA name: `IFC4`, `IFC2X3` or `IFC4X3_ADD2`.
    pub fn name(self) -> &'static str {
        match self {
            Schema::Ifc4 => "IFC4",
            Schema::Ifc2x3 => "IFC2X3",
            Schema::Ifc4x3 => "IFC4X3_ADD2",
        }
    }
    /// Parse `IFC4`, `ifc2x3`, `IFC2X3_TC1`, `IFC4X3`, `IFC4X3_ADD2`, ...
    pub fn parse(s: &str) -> Option<Schema> {
        let u = s.trim().to_ascii_uppercase();
        if u == "IFC4" || u.starts_with("IFC4_") || u == "IFC4ADD2" {
            Some(Schema::Ifc4)
        } else if u.starts_with("IFC2X3") {
            Some(Schema::Ifc2x3)
        } else if u.starts_with("IFC4X3") {
            Some(Schema::Ifc4x3)
        } else {
            None
        }
    }
    /// The schema whose entity layouts a file naming `schema` follows:
    /// IFC2X3 for `IFC2X*`, IFC4X3 for `IFC4X3*`, else IFC4 (also for the
    /// withdrawn IFC4X1 and IFC4X2, which extend it).
    pub fn of_file(schema: &str) -> Schema {
        let u = schema.trim().to_ascii_uppercase();
        if u.starts_with("IFC2X") {
            Schema::Ifc2x3
        } else if u.starts_with("IFC4X3") {
            Schema::Ifc4x3
        } else {
            Schema::Ifc4
        }
    }
    /// Its complete entity and type tables.
    pub fn tables(self) -> &'static Tables {
        match self {
            Schema::Ifc4 => tables::ifc4(),
            Schema::Ifc2x3 => tables::ifc2x3(),
            Schema::Ifc4x3 => tables::ifc4x3(),
        }
    }
}

// ------------------------------------------------------------ element classes

/// One attribute slot after the common prefix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// PredefinedType (or 2X3 ShapeType, BarRole): one of the values of this
    /// enumeration, or `.NOTDEFINED.`
    Pt(&'static str),
    /// Door / window OverallHeight.
    Height,
    /// Door / window OverallWidth.
    Width,
    /// Type objects: ElementType (a label).
    ElemType,
    /// An attribute of this class only (`NominalDiameter`), given by name.
    Own {
        /// Its declaration.
        attr: Attr,
        /// What is written when it is not given; `None`: it must be given.
        default: Option<&'static str>,
    },
}

/// Occurrence + type definitions for one schema.
#[derive(Clone, Debug)]
pub struct Def {
    /// Entity written (may differ from the requested class, e.g. IfcFurniture in 2X3).
    pub entity: &'static str,
    /// Attributes after the 8 common element attributes (GlobalId .. Tag).
    pub slots: Vec<Slot>,
    /// Type entity and its slots after the 8 common type attributes
    /// (GlobalId, OwnerHistory, Name, Description, ApplicableOccurrence,
    /// HasPropertySets, RepresentationMaps, Tag).
    pub ty: Option<(&'static str, Vec<Slot>)>,
}

impl Def {
    /// The attributes that must be given but are not among the names `given`.
    pub fn missing<'a>(&self, given: impl Iterator<Item = &'a str> + Clone) -> Vec<&'static str> {
        let required = self.slots.iter().filter_map(|s| if let Slot::Own { attr, default: None } = s { Some(attr.name) } else { None });
        required.filter(|name| !given.clone().any(|g| g.eq_ignore_ascii_case(name))).collect()
    }
}

/// Attributes every `IfcElement` and every `IfcTypeProduct` has in front.
const COMMON: usize = 8;
const PROXY: &str = "IFCBUILDINGELEMENTPROXY";

/// Whether `a` says what kind of `ty` an instance is: PredefinedType, or the
/// attribute IFC2X3 has for it (`IfcStair.ShapeType`,
/// `IfcTransportElement.OperationType`, `IfcReinforcingBar.BarRole`).
fn is_predefined_type(ty: &str, a: &Attr) -> bool {
    let names_it = |suffix| a.ty.and_then(|t| t.strip_suffix(suffix)) == Some(ty);
    a.kind == Kind::Enumeration && (a.name == "PredefinedType" || names_it("TYPEENUM") || names_it("ROLEENUM"))
}

/// The slots of `ty` after the common attributes.
fn slots(t: &Tables, ty: &str) -> Vec<Slot> {
    let own = t.attributes(ty).into_iter().skip(COMMON);
    own.map(|(_, a)| match (a.name, a.kind) {
        ("OverallHeight", _) => Slot::Height,
        ("OverallWidth", _) => Slot::Width,
        ("ElementType", _) => Slot::ElemType,
        (_, Kind::Enumeration) if is_predefined_type(ty, &a) => Slot::Pt(a.ty.expect("an enumeration has a name")),
        _ => Slot::Own { attr: a, default: default_value(t, &a) },
    })
    .collect()
}

/// What stands for `a` when no value is given; `None` when nothing can (the
/// diameter of an IFC2X3 reinforcing bar).
fn default_value(t: &Tables, a: &Attr) -> Option<&'static str> {
    match a.kind {
        _ if a.optional => Some("$"),
        Kind::Boolean => Some(".F."),
        Kind::Enumeration if t.enumeration(a.ty?)?.contains(&"NOTDEFINED") => Some(".NOTDEFINED."),
        _ => None,
    }
}

/// Whether an instance with these slots can only be written with values given for it.
fn needs_values(slots: &[Slot]) -> bool {
    slots.iter().any(|s| matches!(s, Slot::Own { default: None, .. }))
}

/// The type entity for occurrences of the classes `chain` (a class, then its
/// supertypes): the first that has one, `IfcWallType` for `IfcWallStandardCase`.
fn type_of(t: &Tables, chain: &[&'static str]) -> Option<(&'static str, Vec<Slot>)> {
    let named = |class: &&str| ["TYPE", "STYLE"].iter().find_map(|suffix| t.chain(&format!("{class}{suffix}")).first().copied());
    chain.iter().filter_map(named).find(|ty| t.is_concrete(ty)).map(|ty| (ty, slots(t, ty)))
}

/// Whether `class` is written as an element of its own. Openings,
/// projections and the other feature elements are part of a host element.
fn is_element(t: &Tables, class: &str) -> bool {
    t.is_a(class, "IFCELEMENT") && !t.is_a(class, "IFCFEATUREELEMENT")
}

/// How `schema` writes `class`, an element class of the tables `home`: as
/// itself, or as the nearest of its supertypes that `schema` can write. The
/// flag says whether the class is kept, by the entity or by its type
/// (an IFC2X3 `IfcFlowSegment` typed by `IfcDuctSegmentType`).
fn define(class: &str, home: &Tables, schema: Schema) -> Option<(Def, bool)> {
    let t = schema.tables();
    // IFC2X3 may know the class by its type object only; then that type tells
    // the occurrence: IfcSpaceHeaterType is an IfcEnergyConversionDeviceType
    let by_type = t.chain(&format!("{class}TYPE"));
    let chain: Vec<&'static str> = if t.has(class) || by_type.is_empty() { home.chain(class) } else { by_type.iter().filter_map(|ty| ty.strip_suffix("TYPE")).collect() };
    let elements = chain.iter().filter(|c| t.is_concrete(c) && is_element(t, c));
    let (entity, slots) = elements.map(|c| (*c, slots(t, c))).find(|(_, slots)| !needs_values(slots))?;
    let ty = type_of(t, &chain);
    let kept = entity == class || ty.as_ref().is_some_and(|(ty, _)| ty.strip_suffix("TYPE") == Some(class));
    Some((Def { entity, slots, ty }, kept))
}

/// Every element class of the three schemas and how `schema` writes it.
fn definitions(schema: Schema) -> &'static HashMap<&'static str, (Def, bool)> {
    static ALL: [OnceLock<HashMap<&'static str, (Def, bool)>>; 3] = [const { OnceLock::new() }; 3];
    ALL[schema as usize].get_or_init(|| {
        let mut out = HashMap::new();
        // the schema's own classes first: its supertypes count
        for home in [schema.tables()].into_iter().chain(tables::all()) {
            for class in home.names().filter(|c| is_element(home, c)) {
                if !out.contains_key(class) {
                    if let Some(def) = define(class, home, schema) {
                        out.insert(class, def);
                    }
                }
            }
        }
        out
    })
}

/// The element classes of `schema` with mandatory attributes that only the
/// caller knows: `IfcReinforcingBar`, `IfcReinforcingMesh`, `IfcTendon` of IFC2X3.
fn demanding(schema: Schema) -> &'static HashMap<&'static str, Def> {
    static ALL: [OnceLock<HashMap<&'static str, Def>>; 3] = [const { OnceLock::new() }; 3];
    ALL[schema as usize].get_or_init(|| {
        let t = schema.tables();
        let elements = t.names().filter(|c| t.is_concrete(c) && is_element(t, c)).map(|c| (c, slots(t, c)));
        let demanding = elements.filter(|(_, slots)| needs_values(slots));
        demanding.map(|(entity, slots)| (entity, Def { entity, slots, ty: type_of(t, &t.chain(entity)) })).collect()
    })
}

/// The definition of `class` when `schema` has it but its instances need
/// values for some attributes ([`Def::missing`] names them). Without those
/// values it is written as [`resolve`] says.
pub fn needs_attributes(class: &str, schema: Schema) -> Option<&'static Def> {
    demanding(schema).get(full_name(class).as_str())
}

/// How `schema` writes the element class `class` (any case, with or without
/// `Ifc`), and whether the file keeps that class. When it does not, the
/// definition is the nearest supertype the schema has, or
/// `IfcBuildingElementProxy`: every file stays schema-valid.
pub fn resolve(class: &str, schema: Schema) -> (&'static Def, bool) {
    let all = definitions(schema);
    let (def, kept) = all.get(full_name(class).as_str()).unwrap_or_else(|| &all[PROXY]);
    (def, *kept && (def.entity != PROXY || full_name(class) == PROXY))
}

/// Whether `schema` has `class`, also when it is none of the [`classes`] that are written.
pub(crate) fn has(class: &str, schema: Schema) -> bool {
    schema.tables().has(&full_name(class))
}

/// What a rule of `schema` asks of the instances of `entity` (upper case) that the writer
/// does not give them.
pub(crate) fn unmet_rule(entity: &str, schema: Schema) -> Option<&'static str> {
    let layers = "a material layer set usage";
    match entity {
        "IFCWALLSTANDARDCASE" => Some(layers),
        _ if schema != Schema::Ifc4 => None,
        "IFCSLABSTANDARDCASE" | "IFCPLATESTANDARDCASE" => Some(layers),
        "IFCBEAMSTANDARDCASE" | "IFCCOLUMNSTANDARDCASE" | "IFCMEMBERSTANDARDCASE" => Some("a material profile set usage"),
        "IFCWALLELEMENTEDCASE" | "IFCSLABELEMENTEDCASE" => Some("parts"),
        _ => None,
    }
}

/// The upper-case entity name of `class`, `Ifc` added when missing.
pub(crate) fn full_name(class: &str) -> String {
    let u = class.trim().to_ascii_uppercase();
    if u.starts_with("IFC") {
        u
    } else {
        format!("IFC{u}")
    }
}

/// The element classes `schema` can write as themselves (upper case, sorted),
/// some of them only with the attributes [`needs_attributes`] asks for.
pub fn classes(schema: Schema) -> Vec<&'static str> {
    let plain = definitions(schema).iter().filter(|(class, (def, _))| def.entity == **class).map(|(class, _)| *class);
    let mut out: Vec<&str> = plain.chain(demanding(schema).keys().copied()).collect();
    out.sort_unstable();
    out
}

/// The attribute `name` (any case) as the schemas write it, when some element
/// class or its type has it as one of its own.
pub(crate) fn element_attribute(name: &str) -> Option<&'static str> {
    static ALL: OnceLock<HashMap<String, &'static str>> = OnceLock::new();
    let all = ALL.get_or_init(|| {
        let schemas = [Schema::Ifc2x3, Schema::Ifc4, Schema::Ifc4x3];
        let defs = schemas.into_iter().flat_map(|s| definitions(s).values().map(|(def, _)| def).chain(demanding(s).values()));
        let slots = defs.flat_map(|def| def.slots.iter().chain(def.ty.iter().flat_map(|(_, slots)| slots)));
        slots.filter_map(|s| if let Slot::Own { attr, .. } = s { Some((attr.name.to_ascii_lowercase(), attr.name)) } else { None }).collect()
    });
    all.get(&name.to_ascii_lowercase()).copied()
}

/// The value `given` as one of the enumeration `ty`, upper case and without
/// dots; `Err` with the values it has when it is not one of them.
pub fn enum_value(ty: &str, given: &str, schema: Schema) -> Result<String, &'static [&'static str]> {
    let value = given.trim().trim_matches('.').to_ascii_uppercase();
    match schema.tables().enumeration(ty) {
        Some(values) if !values.contains(&value.as_str()) => Err(values),
        _ => Ok(value),
    }
}

/// Spatial elements are written with `IfcSpace`.
pub fn is_space(class: &str) -> bool {
    class.trim().eq_ignore_ascii_case("IfcSpace") || class.trim().eq_ignore_ascii_case("Space")
}

// ------------------------------------------------------------ attributes by name

/// How an attribute value is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttrKind {
    /// A label or text (`IfcLabel`, `IfcText`, `IfcIdentifier`).
    Text,
    /// A length or other real number.
    Real,
    /// A whole number.
    Integer,
    /// True or false.
    Boolean,
    /// True, false or unknown.
    Logical,
    /// A value of this enumeration (`.NOTDEFINED.`).
    Enum(&'static str),
    /// A GlobalId.
    Guid,
    /// A reference, a list or binary data: raw STEP only.
    Raw,
    /// Anything (a typed value, an attribute given by index, ...).
    Any,
}

impl AttrKind {
    fn of(a: &Attr) -> AttrKind {
        match a.kind {
            Kind::Text if a.ty == Some("IFCGLOBALLYUNIQUEID") => AttrKind::Guid,
            Kind::Text => AttrKind::Text,
            Kind::Real => AttrKind::Real,
            Kind::Integer => AttrKind::Integer,
            Kind::Boolean => AttrKind::Boolean,
            Kind::Logical => AttrKind::Logical,
            Kind::Enumeration => a.ty.map_or(AttrKind::Any, AttrKind::Enum),
            Kind::Entity | Kind::Aggregate | Kind::Binary => AttrKind::Raw,
            Kind::Select => AttrKind::Any,
        }
    }
}

/// Entity families the editor tells apart (IFC2X3, IFC4, IFC4X3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    /// `IfcRoot` only (GlobalId, OwnerHistory, Name, Description):
    /// relationships, property set definitions, other rooted entities.
    Root,
    /// An `IfcObject` that is not an `IfcElement` or spatial element (grids,
    /// ports, annotations, structural items, groups, systems, processes,
    /// controls, resources, actors): `ObjectType` as well.
    Object,
    /// `IfcProject` / `IfcProjectLibrary` (`IfcContext`).
    Context,
    /// Spatial (structure) elements: sites, buildings, storeys, spaces, zones, facilities.
    Spatial,
    /// `IfcElement` (walls, doors, proxies, openings, ...).
    Element,
    /// `IfcTypeObject` (`IfcWallType`, `IfcDoorStyle`, ...).
    TypeObject,
    /// `IfcProperty` subtypes (`IfcPropertySingleValue`, ...).
    Property,
    /// `IfcPhysicalQuantity` subtypes.
    Quantity,
    /// `IfcMaterial`.
    Material,
    /// `IfcClassification`.
    Classification,
    /// Anything else.
    Other,
}

/// The first supertype found decides; every rooted entity ends at `IFCROOT`.
const FAMILIES: &[(&str, Family)] = &[
    ("IFCELEMENT", Family::Element),
    ("IFCSPATIALELEMENT", Family::Spatial),
    ("IFCSPATIALSTRUCTUREELEMENT", Family::Spatial),
    // in IFC2X3 the project is an IfcObject
    ("IFCPROJECT", Family::Context),
    ("IFCCONTEXT", Family::Context),
    ("IFCTYPEOBJECT", Family::TypeObject),
    ("IFCOBJECT", Family::Object),
    ("IFCROOT", Family::Root),
    ("IFCPROPERTY", Family::Property),
    ("IFCPHYSICALQUANTITY", Family::Quantity),
    ("IFCMATERIAL", Family::Material),
    ("IFCCLASSIFICATION", Family::Classification),
];

/// Whether a value of the type `ty` may stand where `t` says `target` (the
/// same type, or a select that has it as a member, at any depth).
pub(crate) fn is_member(t: &Tables, target: &str, ty: &str) -> bool {
    target == ty || t.type_def(target).is_some_and(|def| def.kind == Kind::Select && def.items.iter().any(|item| is_member(t, item, ty)))
}

/// The tables that have the entity `ty`: those of `schema`, else the newest.
fn tables_with(ty: &str, schema: Option<Schema>) -> Option<&'static Tables> {
    schema.map(Schema::tables).into_iter().chain(tables::all()).find(|t| t.has(ty))
}

/// The family of the upper-case entity `ty`, from the newest schema that has
/// it; `None` when no schema has.
fn known_family(ty: &str) -> Option<Family> {
    // asked for every object of a file: looked up once per entity type
    static ALL: OnceLock<HashMap<&'static str, Family>> = OnceLock::new();
    let all = ALL.get_or_init(|| {
        let mut out = HashMap::new();
        for t in tables::all() {
            for name in t.names() {
                let family = t.chain(name).iter().find_map(|c| FAMILIES.iter().find(|f| f.0 == *c));
                out.entry(name).or_insert(family.map_or(Family::Other, |f| f.1));
            }
        }
        out
    });
    all.get(ty).copied()
}

/// Whether the upper-case entity name `ty` is that of an `IfcTypeObject`
/// (`IFCWALLTYPE`, `IFCDOORSTYLE`, ...). A name of no schema is judged by its ending.
pub fn is_type_name(ty: &str) -> bool {
    match known_family(ty) {
        Some(family) => family == Family::TypeObject,
        None => (ty.ends_with("TYPE") || ty.ends_with("STYLE")) && !ty.starts_with("IFCREL"),
    }
}

/// Whether the upper-case value type `ty` holds whole numbers only, in every
/// schema that has it.
pub fn is_integer_type(ty: &str) -> bool {
    let mut kinds = tables::all().into_iter().filter_map(|t| t.type_def(ty)).map(|t| t.kind).peekable();
    kinds.peek().is_some() && kinds.all(|k| k == Kind::Integer)
}

/// Whether `ty` holds whole numbers only in `schema` (`IfcCountMeasure` does
/// in IFC4X3, not before).
pub fn is_integer_in(ty: &str, schema: Schema) -> bool {
    schema.tables().type_def(ty).map_or_else(|| is_integer_type(ty), |t| t.kind == Kind::Integer)
}

/// The family of the upper-case entity `ty`. The caller tells what the
/// entity looks like: `rooted` (its first attribute is a GlobalId), and for
/// an entity of no schema `product_like` (an `IfcProduct` layout:
/// ObjectPlacement and Representation unset or pointing at a placement / a
/// product representation).
pub fn family(ty: &str, rooted: bool, product_like: bool) -> Family {
    match known_family(ty) {
        // laid out as no rooted entity is: nothing is known about it
        Some(Family::Root | Family::Object | Family::Context | Family::Spatial | Family::Element | Family::TypeObject) if !rooted => Family::Other,
        Some(family) => family,
        None if !rooted => Family::Other,
        None if is_type_name(ty) => Family::TypeObject,
        None if product_like => Family::Element,
        None => Family::Root,
    }
}

/// The attributes of the upper-case entity `ty`: from `schema`, else from the
/// newest schema that has the entity. For an entity of no schema, those every
/// entity of its `family` has.
fn attributes(ty: &str, family: Family, schema: Schema) -> Vec<(usize, Attr)> {
    let known = if tables_with(ty, None).is_some() {
        ty
    } else {
        match family {
            Family::Root => "IFCROOT",
            Family::Object => "IFCOBJECT",
            Family::Context => "IFCPROJECT",
            Family::Spatial => "IFCSPATIALSTRUCTUREELEMENT",
            Family::Element => "IFCELEMENT",
            Family::TypeObject => "IFCTYPEOBJECT",
            _ => return vec![],
        }
    };
    tables_with(known, Some(schema)).map_or_else(Vec::new, |t| t.attributes(known))
}

/// Index and kind of the attribute `name` (any case, `_` ignored) of the
/// upper-case entity `ty` of `family` (see [`family`]), or `None` when the
/// entity has no such attribute.
pub fn attribute(ty: &str, family: Family, name: &str, schema: Schema) -> Option<(usize, AttrKind)> {
    let wanted = name.replace('_', "");
    let all = attributes(ty, family, schema);
    let named = |n: &str| all.iter().find(|(_, a)| a.name.eq_ignore_ascii_case(n));
    let found = named(&wanted).or_else(|| match wanted.to_ascii_lowercase().as_str() {
        // IFC2X3 stairs, roofs, ... name it ShapeType or OperationType
        "predefinedtype" => all.iter().find(|(_, a)| is_predefined_type(ty, a)),
        // IFC4X3 renamed the description of a property
        "description" if family == Family::Property => named("Specification"),
        "specification" if family == Family::Property => named("Description"),
        _ => None,
    });
    found.map(|(i, a)| (*i, AttrKind::of(a)))
}

/// The names of the attributes of this entity (for messages).
pub fn attribute_names(ty: &str, family: Family, schema: Schema) -> Vec<&'static str> {
    attributes(ty, family, schema).iter().map(|(_, a)| a.name).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attributes_by_family() {
        let f = |ty: &str| family(ty, true, true);
        assert_eq!(f("IFCWALL"), Family::Element);
        assert_eq!(f("IFCPROPERTYSET"), Family::Root);
        assert_eq!(f("IFCRELAGGREGATES"), Family::Root);
        assert_eq!(f("IFCGRID"), Family::Object);
        assert_eq!(f("IFCDOORSTYLE"), Family::TypeObject);
        assert_eq!(family("IFCPROPERTYSINGLEVALUE", true, false), Family::Property);
        assert_eq!(family("IFCMATERIAL", true, false), Family::Material);
        assert_eq!(family("IFCWALL", false, true), Family::Other);
        assert_eq!(family("IFCCOSTITEM", true, true), Family::Object);
        let a = |ty: &str, n: &str, s: Schema| attribute(ty, f(ty), n, s).map(|x| x.0);
        assert_eq!(a("IFCPROPERTYSET", "ObjectType", Schema::Ifc4), None);
        assert_eq!(a("IFCRELAGGREGATES", "ObjectType", Schema::Ifc4), None);
        assert_eq!(a("IFCGRID", "Tag", Schema::Ifc4), None);
        assert_eq!(a("IFCPORT", "Tag", Schema::Ifc4), None);
        assert_eq!(a("IFCDOORSTYLE", "ElementType", Schema::Ifc2x3), None);
        assert_eq!(a("IFCDOORSTYLE", "OperationType", Schema::Ifc2x3), Some(8));
        assert_eq!(a("IFCWALLTYPE", "PredefinedType", Schema::Ifc4), Some(9));
        assert_eq!(a("IFCWALL", "PredefinedType", Schema::Ifc4), Some(8));
        assert_eq!(a("IFCWALL", "PredefinedType", Schema::Ifc2x3), None);
        assert_eq!(a("IFCDOOR", "OverallWidth", Schema::Ifc4), Some(9));
        assert_eq!(a("IFCBUILDINGSTOREY", "Elevation", Schema::Ifc4), Some(9));
        assert_eq!(a("IFCSPACE", "PredefinedType", Schema::Ifc2x3), None);
        assert_eq!(attribute("IFCPROPERTYSINGLEVALUE", Family::Property, "Name", Schema::Ifc4).map(|x| x.0), Some(0));
        assert_eq!(attribute("IFCMATERIAL", Family::Material, "Category", Schema::Ifc4).map(|x| x.0), Some(2));
        assert_eq!(attribute("IFCMATERIAL", Family::Material, "Category", Schema::Ifc2x3), None);
        assert_eq!(attribute("IFCCLASSIFICATION", Family::Classification, "Name", Schema::Ifc4).map(|x| x.0), Some(3));
        assert_eq!(attribute_names("IFCPROPERTYSET", Family::Root, Schema::Ifc4), ["GlobalId", "OwnerHistory", "Name", "Description", "HasProperties"]);
    }

    #[test]
    fn lookup() {
        let (d, known) = resolve("IfcWall", Schema::Ifc4);
        assert!(known);
        assert_eq!(d.entity, "IFCWALL");
        assert_eq!(d.slots.len(), 1);
        let (d, _) = resolve("wall", Schema::Ifc2x3);
        assert_eq!(d.slots.len(), 0);
        let (d, known) = resolve("IfcToilet", Schema::Ifc4);
        assert!(!known);
        assert_eq!(d.entity, "IFCBUILDINGELEMENTPROXY");
        assert_eq!(resolve("IfcFurniture", Schema::Ifc2x3).0.entity, "IFCFURNISHINGELEMENT");
        assert_eq!(resolve("IfcDoor", Schema::Ifc4).0.slots.len(), 5);
        assert_eq!(Schema::parse("ifc2x3_tc1"), Some(Schema::Ifc2x3));
        assert_eq!(Schema::parse("IFC4"), Some(Schema::Ifc4));
        assert_eq!(Schema::parse("IFC4X3"), Some(Schema::Ifc4x3));
        assert_eq!(Schema::parse("IFC5"), None);
    }

    /// Every element class of a schema is written as itself; the only ones
    /// left out need values from the caller.
    #[test]
    fn every_element_class_is_known() {
        for (schema, left_out) in [(Schema::Ifc2x3, &["IFCREINFORCINGBAR", "IFCREINFORCINGMESH", "IFCTENDON"][..]), (Schema::Ifc4, &[]), (Schema::Ifc4x3, &[])] {
            let t = schema.tables();
            let mut missing: Vec<&str> = t.names().filter(|c| t.is_concrete(c) && is_element(t, c) && resolve(c, schema).0.entity != *c).collect();
            missing.sort_unstable();
            assert_eq!(missing, left_out, "{schema:?}");
            for class in classes(schema) {
                assert!(resolve(class, schema).1 || needs_attributes(class, schema).is_some(), "{class}");
            }
        }
        assert_eq!([Schema::Ifc2x3, Schema::Ifc4, Schema::Ifc4x3].map(|s| classes(s).len()), [47, 125, 145]);
    }

    #[test]
    fn classes_that_need_attributes() {
        let bar = needs_attributes("IfcReinforcingBar", Schema::Ifc2x3).expect("IFC2X3 asks for its diameter");
        assert_eq!(bar.missing(std::iter::empty()), ["NominalDiameter", "CrossSectionArea"]);
        assert_eq!(bar.missing(["nominaldiameter"].into_iter()), ["CrossSectionArea"]);
        assert!(bar.slots.contains(&Slot::Pt("IFCREINFORCINGBARROLEENUM")));
        assert!(needs_attributes("IfcReinforcingBar", Schema::Ifc4).is_none());
        assert!(needs_attributes("IfcWall", Schema::Ifc2x3).is_none());
        for schema in [Schema::Ifc2x3, Schema::Ifc4, Schema::Ifc4x3] {
            for (def, _) in definitions(schema).values() {
                assert!(!def.ty.as_ref().is_some_and(|(_, slots)| needs_values(slots)), "{:?}", def.ty);
            }
        }
    }

    /// The first attribute after the common ones is where the writer continues.
    #[test]
    fn elements_and_types_share_their_first_attributes() {
        for schema in [Schema::Ifc2x3, Schema::Ifc4, Schema::Ifc4x3] {
            let t = schema.tables();
            for (def, _) in definitions(schema).values() {
                assert_eq!(t.attributes(def.entity)[COMMON - 1].1.name, "Tag", "{}", def.entity);
                assert_eq!(t.attribute_count(def.entity), COMMON + def.slots.len(), "{}", def.entity);
                if let Some((ty, slots)) = &def.ty {
                    assert_eq!(t.attributes(ty)[COMMON - 1].1.name, "Tag", "{ty}");
                    assert_eq!(t.attribute_count(ty), COMMON + slots.len(), "{ty}");
                }
            }
        }
    }

    #[test]
    fn classes_another_schema_has() {
        let get = |class: &str, s: Schema| {
            let (d, kept) = resolve(class, s);
            (d.entity, d.ty.as_ref().map(|t| t.0), kept)
        };
        assert_eq!(get("IfcDuctSegment", Schema::Ifc4), ("IFCDUCTSEGMENT", Some("IFCDUCTSEGMENTTYPE"), true));
        assert_eq!(get("IfcDuctSegment", Schema::Ifc2x3), ("IFCFLOWSEGMENT", Some("IFCDUCTSEGMENTTYPE"), true));
        assert_eq!(get("IfcWallElementedCase", Schema::Ifc4x3), ("IFCWALL", Some("IFCWALLTYPE"), false));
        assert_eq!(get("IfcPavement", Schema::Ifc4x3), ("IFCPAVEMENT", Some("IFCPAVEMENTTYPE"), true));
        assert_eq!(get("IfcPavement", Schema::Ifc4).0, PROXY);
        assert!(!get("IfcPavement", Schema::Ifc4).2);
        assert_eq!(get("IfcReinforcingBar", Schema::Ifc2x3).0, PROXY, "its diameter is mandatory");
        assert_eq!(get("IfcDoor", Schema::Ifc2x3).1, Some("IFCDOORSTYLE"));
        assert_eq!(get("IfcRoof", Schema::Ifc2x3), ("IFCROOF", None, true));
        assert_eq!(resolve("IfcRoof", Schema::Ifc2x3).0.slots, [Slot::Pt("IFCROOFTYPEENUM")]);
        // openings belong to a host
        assert_eq!(get("IfcOpeningElement", Schema::Ifc4).0, PROXY);
    }

    #[test]
    fn values_of_enumerations() {
        assert_eq!(enum_value("IFCWALLTYPEENUM", ".solidwall.", Schema::Ifc4).unwrap(), "SOLIDWALL");
        assert!(enum_value("IFCWALLTYPEENUM", "retainingwall", Schema::Ifc4).unwrap_err().contains(&"SOLIDWALL"));
        assert!(enum_value("IFCWALLTYPEENUM", "retainingwall", Schema::Ifc4x3).is_ok());
    }

    #[test]
    fn attributes_of_every_entity() {
        let a = |ty: &str, n: &str, s: Schema| attribute(ty, family(ty, true, true), n, s);
        assert_eq!(a("IFCDUCTSEGMENT", "PredefinedType", Schema::Ifc4), Some((8, AttrKind::Enum("IFCDUCTSEGMENTTYPEENUM"))));
        assert_eq!(a("IFCSTAIRFLIGHT", "number_of_risers", Schema::Ifc4), Some((8, AttrKind::Integer)));
        assert_eq!(a("IFCTASK", "IsMilestone", Schema::Ifc4), Some((9, AttrKind::Boolean)));
        assert_eq!(a("IFCWALL", "ObjectPlacement", Schema::Ifc4), Some((5, AttrKind::Raw)));
        assert_eq!(a("IFCSTAIR", "PredefinedType", Schema::Ifc2x3), Some((8, AttrKind::Enum("IFCSTAIRTYPEENUM"))));
        assert_eq!(a("IFCPROPERTYSINGLEVALUE", "Description", Schema::Ifc4x3), Some((1, AttrKind::Text)));
        assert_eq!(a("IFCSIUNIT", "Dimensions", Schema::Ifc4), None, "derived");
        assert_eq!(attribute("IFCCARTESIANPOINT", Family::Other, "Coordinates", Schema::Ifc4), Some((0, AttrKind::Raw)));
        // of no schema: what its family has
        assert_eq!(a("IFCTUNNELLING", "Tag", Schema::Ifc4), Some((7, AttrKind::Text)));
        assert_eq!(a("IFCTUNNELLING", "PredefinedType", Schema::Ifc4), None);
        assert!(!is_type_name("IFCSURFACESTYLE") && is_type_name("IFCWINDOWSTYLE") && is_type_name("IFCTUNNELLINGTYPE"));
        assert!(is_integer_type("IFCINTEGER") && !is_integer_type("IFCCOUNTMEASURE") && !is_integer_type("IFCNOTHING"));
        assert!(is_integer_in("IFCCOUNTMEASURE", Schema::Ifc4x3) && !is_integer_in("IFCCOUNTMEASURE", Schema::Ifc4));
    }
}
