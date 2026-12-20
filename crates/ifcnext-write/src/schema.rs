//! The schema knowledge the writer needs: for each supported element class,
//! the attributes that follow the eight common `IfcElement` attributes
//! (GlobalId .. Tag) in IFC4 and IFC2X3, and its type object.
//!
//! Classes not in the table are written as `IfcBuildingElementProxy` with the
//! requested class name in `ObjectType`, so every file stays schema-valid.

/// Output schema.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Schema {
    /// IFC4 (the default).
    #[default]
    Ifc4,
    /// IFC2X3.
    Ifc2x3,
}

impl Schema {
    /// FILE_SCHEMA name: `IFC4` or `IFC2X3`.
    pub fn name(self) -> &'static str {
        match self {
            Schema::Ifc4 => "IFC4",
            Schema::Ifc2x3 => "IFC2X3",
        }
    }
    /// Parse `IFC4`, `ifc2x3`, `IFC2X3_TC1`, ...
    pub fn parse(s: &str) -> Option<Schema> {
        let u = s.trim().to_ascii_uppercase();
        if u == "IFC4" || u.starts_with("IFC4_") || u == "IFC4ADD2" {
            Some(Schema::Ifc4)
        } else if u.starts_with("IFC2X3") {
            Some(Schema::Ifc2x3)
        } else {
            None
        }
    }
}

/// One attribute slot after the common prefix.
#[derive(Clone, Copy, Debug)]
pub enum Slot {
    /// `$`
    Null,
    /// PredefinedType (or 2X3 ShapeType): the user's value or `.NOTDEFINED.`
    Pt,
    /// Raw STEP text.
    Lit(&'static str),
    /// Door / window OverallHeight.
    Height,
    /// Door / window OverallWidth.
    Width,
    /// Type objects: ElementType (a label).
    ElemType,
}

use Slot::*;

/// Occurrence + type definitions for one schema.
#[derive(Clone, Copy, Debug)]
pub struct Def {
    /// Entity written (may differ from the requested class, e.g. IfcFurniture in 2X3).
    pub entity: &'static str,
    /// Attributes after the 8 common element attributes (GlobalId .. Tag).
    pub slots: &'static [Slot],
    /// Type entity and its slots after the 8 common type attributes
    /// (GlobalId, OwnerHistory, Name, Description, ApplicableOccurrence,
    /// HasPropertySets, RepresentationMaps, Tag).
    pub ty: Option<(&'static str, &'static [Slot])>,
}

const PT: &[Slot] = &[Pt];
const NONE: &[Slot] = &[];
const TY_PT: &[Slot] = &[ElemType, Pt];
const TY: &[Slot] = &[ElemType];

/// (requested class, IFC4 definition, IFC2X3 definition)
#[rustfmt::skip]
const TABLE: &[(&str, Def, Def)] = &[
    ("IFCWALL", Def { entity: "IFCWALL", slots: PT, ty: Some(("IFCWALLTYPE", TY_PT)) }, Def { entity: "IFCWALL", slots: NONE, ty: Some(("IFCWALLTYPE", TY_PT)) }),
    ("IFCWALLSTANDARDCASE", Def { entity: "IFCWALLSTANDARDCASE", slots: PT, ty: Some(("IFCWALLTYPE", TY_PT)) }, Def { entity: "IFCWALLSTANDARDCASE", slots: NONE, ty: Some(("IFCWALLTYPE", TY_PT)) }),
    ("IFCCURTAINWALL", Def { entity: "IFCCURTAINWALL", slots: PT, ty: Some(("IFCCURTAINWALLTYPE", TY_PT)) }, Def { entity: "IFCCURTAINWALL", slots: NONE, ty: Some(("IFCCURTAINWALLTYPE", TY_PT)) }),
    ("IFCSLAB", Def { entity: "IFCSLAB", slots: PT, ty: Some(("IFCSLABTYPE", TY_PT)) }, Def { entity: "IFCSLAB", slots: PT, ty: Some(("IFCSLABTYPE", TY_PT)) }),
    ("IFCBEAM", Def { entity: "IFCBEAM", slots: PT, ty: Some(("IFCBEAMTYPE", TY_PT)) }, Def { entity: "IFCBEAM", slots: NONE, ty: Some(("IFCBEAMTYPE", TY_PT)) }),
    ("IFCCOLUMN", Def { entity: "IFCCOLUMN", slots: PT, ty: Some(("IFCCOLUMNTYPE", TY_PT)) }, Def { entity: "IFCCOLUMN", slots: NONE, ty: Some(("IFCCOLUMNTYPE", TY_PT)) }),
    ("IFCMEMBER", Def { entity: "IFCMEMBER", slots: PT, ty: Some(("IFCMEMBERTYPE", TY_PT)) }, Def { entity: "IFCMEMBER", slots: NONE, ty: Some(("IFCMEMBERTYPE", TY_PT)) }),
    ("IFCPLATE", Def { entity: "IFCPLATE", slots: PT, ty: Some(("IFCPLATETYPE", TY_PT)) }, Def { entity: "IFCPLATE", slots: NONE, ty: Some(("IFCPLATETYPE", TY_PT)) }),
    ("IFCCOVERING", Def { entity: "IFCCOVERING", slots: PT, ty: Some(("IFCCOVERINGTYPE", TY_PT)) }, Def { entity: "IFCCOVERING", slots: PT, ty: Some(("IFCCOVERINGTYPE", TY_PT)) }),
    ("IFCRAILING", Def { entity: "IFCRAILING", slots: PT, ty: Some(("IFCRAILINGTYPE", TY_PT)) }, Def { entity: "IFCRAILING", slots: PT, ty: Some(("IFCRAILINGTYPE", TY_PT)) }),
    ("IFCROOF", Def { entity: "IFCROOF", slots: PT, ty: Some(("IFCROOFTYPE", TY_PT)) }, Def { entity: "IFCROOF", slots: PT, ty: None }),
    ("IFCSTAIR", Def { entity: "IFCSTAIR", slots: PT, ty: Some(("IFCSTAIRTYPE", TY_PT)) }, Def { entity: "IFCSTAIR", slots: PT, ty: None }),
    ("IFCSTAIRFLIGHT", Def { entity: "IFCSTAIRFLIGHT", slots: &[Null, Null, Null, Null, Pt], ty: Some(("IFCSTAIRFLIGHTTYPE", TY_PT)) }, Def { entity: "IFCSTAIRFLIGHT", slots: &[Null, Null, Null, Null], ty: Some(("IFCSTAIRFLIGHTTYPE", TY_PT)) }),
    ("IFCRAMP", Def { entity: "IFCRAMP", slots: PT, ty: Some(("IFCRAMPTYPE", TY_PT)) }, Def { entity: "IFCRAMP", slots: PT, ty: None }),
    ("IFCRAMPFLIGHT", Def { entity: "IFCRAMPFLIGHT", slots: PT, ty: Some(("IFCRAMPFLIGHTTYPE", TY_PT)) }, Def { entity: "IFCRAMPFLIGHT", slots: NONE, ty: Some(("IFCRAMPFLIGHTTYPE", TY_PT)) }),
    ("IFCFOOTING", Def { entity: "IFCFOOTING", slots: PT, ty: Some(("IFCFOOTINGTYPE", TY_PT)) }, Def { entity: "IFCFOOTING", slots: PT, ty: None }),
    ("IFCPILE", Def { entity: "IFCPILE", slots: &[Pt, Null], ty: Some(("IFCPILETYPE", TY_PT)) }, Def { entity: "IFCPILE", slots: &[Pt, Null], ty: None }),
    ("IFCBUILDINGELEMENTPROXY", Def { entity: "IFCBUILDINGELEMENTPROXY", slots: PT, ty: Some(("IFCBUILDINGELEMENTPROXYTYPE", TY_PT)) }, Def { entity: "IFCBUILDINGELEMENTPROXY", slots: &[Null], ty: Some(("IFCBUILDINGELEMENTPROXYTYPE", TY_PT)) }),
    ("IFCDOOR", Def { entity: "IFCDOOR", slots: &[Height, Width, Pt, Null, Null], ty: Some(("IFCDOORTYPE", &[ElemType, Pt, Lit(".NOTDEFINED."), Null, Null])) },
               Def { entity: "IFCDOOR", slots: &[Height, Width], ty: Some(("IFCDOORSTYLE", &[Lit(".NOTDEFINED."), Lit(".NOTDEFINED."), Lit(".F."), Lit(".F.")])) }),
    ("IFCWINDOW", Def { entity: "IFCWINDOW", slots: &[Height, Width, Pt, Null, Null], ty: Some(("IFCWINDOWTYPE", &[ElemType, Pt, Lit(".NOTDEFINED."), Null, Null])) },
                 Def { entity: "IFCWINDOW", slots: &[Height, Width], ty: Some(("IFCWINDOWSTYLE", &[Lit(".NOTDEFINED."), Lit(".NOTDEFINED."), Lit(".F."), Lit(".F.")])) }),
    ("IFCFURNITURE", Def { entity: "IFCFURNITURE", slots: PT, ty: Some(("IFCFURNITURETYPE", &[ElemType, Lit(".NOTDEFINED."), Pt])) }, Def { entity: "IFCFURNISHINGELEMENT", slots: NONE, ty: Some(("IFCFURNITURETYPE", &[ElemType, Lit(".NOTDEFINED.")])) }),
    ("IFCFURNISHINGELEMENT", Def { entity: "IFCFURNISHINGELEMENT", slots: NONE, ty: Some(("IFCFURNISHINGELEMENTTYPE", TY)) }, Def { entity: "IFCFURNISHINGELEMENT", slots: NONE, ty: Some(("IFCFURNISHINGELEMENTTYPE", TY)) }),
    ("IFCFLOWTERMINAL", Def { entity: "IFCFLOWTERMINAL", slots: NONE, ty: None }, Def { entity: "IFCFLOWTERMINAL", slots: NONE, ty: None }),
    ("IFCSANITARYTERMINAL", Def { entity: "IFCSANITARYTERMINAL", slots: PT, ty: Some(("IFCSANITARYTERMINALTYPE", TY_PT)) }, Def { entity: "IFCFLOWTERMINAL", slots: NONE, ty: Some(("IFCSANITARYTERMINALTYPE", TY_PT)) }),
    ("IFCLIGHTFIXTURE", Def { entity: "IFCLIGHTFIXTURE", slots: PT, ty: Some(("IFCLIGHTFIXTURETYPE", TY_PT)) }, Def { entity: "IFCFLOWTERMINAL", slots: NONE, ty: Some(("IFCLIGHTFIXTURETYPE", TY_PT)) }),
    ("IFCAIRTERMINAL", Def { entity: "IFCAIRTERMINAL", slots: PT, ty: Some(("IFCAIRTERMINALTYPE", TY_PT)) }, Def { entity: "IFCFLOWTERMINAL", slots: NONE, ty: Some(("IFCAIRTERMINALTYPE", TY_PT)) }),
    ("IFCDISCRETEACCESSORY", Def { entity: "IFCDISCRETEACCESSORY", slots: PT, ty: Some(("IFCDISCRETEACCESSORYTYPE", TY_PT)) }, Def { entity: "IFCDISCRETEACCESSORY", slots: NONE, ty: None }),
    ("IFCTRANSPORTELEMENT", Def { entity: "IFCTRANSPORTELEMENT", slots: PT, ty: Some(("IFCTRANSPORTELEMENTTYPE", TY_PT)) }, Def { entity: "IFCTRANSPORTELEMENT", slots: &[Pt, Null, Null], ty: Some(("IFCTRANSPORTELEMENTTYPE", TY_PT)) }),
    ("IFCCHIMNEY", Def { entity: "IFCCHIMNEY", slots: PT, ty: Some(("IFCCHIMNEYTYPE", TY_PT)) }, Def { entity: "IFCBUILDINGELEMENTPROXY", slots: &[Null], ty: None }),
    ("IFCSHADINGDEVICE", Def { entity: "IFCSHADINGDEVICE", slots: PT, ty: Some(("IFCSHADINGDEVICETYPE", TY_PT)) }, Def { entity: "IFCBUILDINGELEMENTPROXY", slots: &[Null], ty: None }),
];

/// Resolve the requested class. Returns the definition and whether the class
/// was known (unknown classes become building element proxies).
pub fn resolve(class: &str, schema: Schema) -> (Def, bool) {
    let mut u = class.trim().to_ascii_uppercase();
    if !u.starts_with("IFC") {
        u.insert_str(0, "IFC");
    }
    let pick = |r: &(&str, Def, Def)| if schema == Schema::Ifc4 { r.1 } else { r.2 };
    match TABLE.iter().find(|r| r.0 == u) {
        Some(r) => (pick(r), true),
        None => (pick(TABLE.iter().find(|r| r.0 == "IFCBUILDINGELEMENTPROXY").unwrap()), false),
    }
}

/// Supported element classes (upper case).
pub fn classes() -> impl Iterator<Item = &'static str> {
    TABLE.iter().map(|r| r.0)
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
    /// An enumeration (`.NOTDEFINED.`).
    Enum,
    /// A GlobalId.
    Guid,
    /// Anything (a reference, a typed value, ...).
    Any,
}

/// Entity families whose attribute layout the editor knows (IFC2X3, IFC4, IFC4X3).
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
    /// Anything else: attributes by index only.
    Other,
}

/// IfcObjects that are not IfcElements (nor spatial): products such as grids
/// and ports, and non-products. Upper case; a trailing `*` is a prefix.
const NOT_ELEMENTS: &[&str] = &[
    "IFCGRID", "IFCANNOTATION", "IFCPORT", "IFCDISTRIBUTIONPORT", "IFCPROXY", "IFCSTRUCTURAL*", "IFCALIGNMENT*", "IFCREFERENT", "IFCLINEARPOSITIONINGELEMENT",
    "IFCPOSITIONINGELEMENT", "IFCLINEARELEMENT", "IFCACTOR", "IFCOCCUPANT", "IFCGROUP", "IFCSYSTEM", "IFCZONE", "IFCBUILDINGSYSTEM", "IFCBUILTSYSTEM",
    "IFCDISTRIBUTIONSYSTEM", "IFCDISTRIBUTIONCIRCUIT", "IFCELECTRICALCIRCUIT", "IFCINVENTORY", "IFCASSET", "IFCTASK", "IFCPROCEDURE", "IFCEVENT",
    "IFCCOSTITEM", "IFCCOSTSCHEDULE", "IFCWORKPLAN", "IFCWORKSCHEDULE", "IFCWORKCALENDAR", "IFCPERMIT", "IFCACTIONREQUEST", "IFCPERFORMANCEHISTORY",
    "IFCPROJECTORDER", "IFCPROJECTORDERRECORD", "IFCSCHEDULETIMECONTROL", "IFCTIMESERIESSCHEDULE", "IFCCONDITION", "IFCCONDITIONCRITERION",
    "IFCEQUIPMENTSTANDARD", "IFCFURNITURESTANDARD", "IFCSERVICELIFE", "IFCMOVE", "IFCORDERACTION", "IFCPURCHASESTOCK*",
];

/// Spatial (structure) elements.
pub const SPATIAL: &[&str] = &[
    "IFCSITE", "IFCBUILDING", "IFCBUILDINGSTOREY", "IFCSPACE", "IFCEXTERNALSPATIALELEMENT", "IFCSPATIALZONE", "IFCFACILITY", "IFCFACILITYPART",
    "IFCBRIDGE", "IFCBRIDGEPART", "IFCROAD", "IFCROADPART", "IFCRAILWAY", "IFCRAILWAYPART", "IFCMARINEFACILITY", "IFCMARINEPART",
];

const PROPERTIES: &[&str] = &[
    "IFCPROPERTYSINGLEVALUE", "IFCPROPERTYENUMERATEDVALUE", "IFCPROPERTYBOUNDEDVALUE", "IFCPROPERTYLISTVALUE", "IFCPROPERTYREFERENCEVALUE",
    "IFCPROPERTYTABLEVALUE", "IFCCOMPLEXPROPERTY",
];
const QUANTITIES: &[&str] = &[
    "IFCQUANTITYLENGTH", "IFCQUANTITYAREA", "IFCQUANTITYVOLUME", "IFCQUANTITYCOUNT", "IFCQUANTITYWEIGHT", "IFCQUANTITYTIME", "IFCQUANTITYNUMBER",
    "IFCPHYSICALCOMPLEXQUANTITY",
];

fn listed(list: &[&str], ty: &str) -> bool {
    list.iter().any(|p| match p.strip_suffix('*') {
        Some(prefix) => ty.starts_with(prefix),
        None => *p == ty,
    })
}

/// Whether the upper-case entity name `ty` is that of an `IfcTypeObject`
/// (`IFCWALLTYPE`, `IFCDOORSTYLE`, ...) when the entity is rooted.
pub fn is_type_name(ty: &str) -> bool {
    (ty.ends_with("TYPE") || ty.ends_with("STYLE") || ty == "IFCTYPEOBJECT") && !ty.starts_with("IFCREL")
}

/// Whether the upper-case value type `ty` holds whole numbers only.
pub fn is_integer_type(ty: &str) -> bool {
    matches!(
        ty,
        "IFCINTEGER" | "IFCPOSITIVEINTEGER" | "IFCDAYINMONTHNUMBER" | "IFCMONTHINYEARNUMBER" | "IFCYEARNUMBER" | "IFCTIMESTAMP" | "IFCINTEGERCOUNTRATEMEASURE"
    )
}

/// The family of the upper-case entity `ty`. The caller tells what the
/// entity looks like: `rooted` (its first attribute is a GlobalId) and
/// `product_like` (an `IfcProduct` layout: ObjectPlacement and Representation
/// unset or pointing at a placement / a product representation).
pub fn family(ty: &str, rooted: bool, product_like: bool) -> Family {
    if PROPERTIES.contains(&ty) {
        return Family::Property;
    }
    if QUANTITIES.contains(&ty) {
        return Family::Quantity;
    }
    match ty {
        "IFCMATERIAL" => return Family::Material,
        "IFCCLASSIFICATION" => return Family::Classification,
        _ => {}
    }
    if !rooted || ty.starts_with("IFCMATERIAL") || (ty.starts_with("IFCPROPERTY") && !ty.starts_with("IFCPROPERTYSET")) {
        return Family::Other;
    }
    if ty.starts_with("IFCREL") || ty.starts_with("IFCPROPERTYSET") || ty == "IFCELEMENTQUANTITY" || ty.ends_with("TEMPLATE") || ty.ends_with("PROPERTIES") {
        return Family::Root;
    }
    if ty == "IFCPROJECT" || ty == "IFCPROJECTLIBRARY" {
        return Family::Context;
    }
    if SPATIAL.contains(&ty) {
        return Family::Spatial;
    }
    if is_type_name(ty) {
        return Family::TypeObject;
    }
    if listed(NOT_ELEMENTS, ty) || ty.ends_with("RESOURCE") {
        return Family::Object;
    }
    if product_like {
        Family::Element
    } else {
        Family::Root
    }
}

/// PredefinedType / OverallHeight / OverallWidth of an element or element
/// type of the writer's table: (index, kind).
fn table_slot(ty: &str, n: &str, schema: Schema) -> Option<(usize, AttrKind)> {
    let want = |s: &Slot| match n {
        "predefinedtype" => matches!(s, Slot::Pt),
        "overallheight" => matches!(s, Slot::Height),
        "overallwidth" => matches!(s, Slot::Width),
        _ => false,
    };
    let kind = if n == "predefinedtype" { AttrKind::Enum } else { AttrKind::Real };
    for r in TABLE {
        let def = if schema == Schema::Ifc4 { r.1 } else { r.2 };
        if def.entity == ty {
            return def.slots.iter().position(want).map(|p| (8 + p, kind));
        }
        if let Some((t, slots)) = def.ty {
            if t == ty {
                return slots.iter().position(want).map(|p| (8 + p, kind));
            }
        }
    }
    None
}

/// [`attribute`] for the attributes only spatial elements have.
fn spatial_attribute(ty: &str, n: &str, schema: Schema) -> Option<(usize, AttrKind)> {
    use AttrKind::*;
    let ifc4 = schema == Schema::Ifc4;
    let zone = ty == "IFCSPATIALZONE" || ty == "IFCEXTERNALSPATIALELEMENT";
    match (ty, n) {
        (_, "longname") => Some((7, Text)),
        (_, "predefinedtype") if zone => Some((8, Enum)),
        (_, "compositiontype") if !zone => Some((8, Enum)),
        ("IFCBUILDINGSTOREY", "elevation") => Some((9, Real)),
        ("IFCBUILDING", "elevationofrefheight") => Some((9, Real)),
        ("IFCBUILDING", "elevationofterrain") => Some((10, Real)),
        ("IFCSITE", "refelevation") => Some((11, Real)),
        ("IFCSITE", "landtitlenumber") => Some((12, Text)),
        ("IFCSPACE", "predefinedtype") if ifc4 => Some((9, Enum)),
        ("IFCSPACE", "interiororexteriorspace") if !ifc4 => Some((9, Enum)),
        ("IFCSPACE", "elevationwithflooring") => Some((10, Real)),
        ("IFCBRIDGE" | "IFCROAD" | "IFCRAILWAY" | "IFCMARINEFACILITY", "predefinedtype") if ifc4 => Some((9, Enum)),
        _ => None,
    }
}

/// [`attribute`] for the attributes only type objects have.
fn type_object_attribute(ty: &str, n: &str, schema: Schema) -> Option<(usize, AttrKind)> {
    use AttrKind::*;
    let process = matches!(ty, "IFCTASKTYPE" | "IFCEVENTTYPE" | "IFCPROCEDURETYPE");
    let resource = ty.ends_with("RESOURCETYPE");
    match n {
        "applicableoccurrence" => Some((4, Text)),
        _ if ty == "IFCTYPEOBJECT" => None,
        "identification" if process || resource => Some((6, Text)),
        "longdescription" if process || resource => Some((7, Text)),
        "processtype" if process => Some((8, Text)),
        "resourcetype" if resource => Some((8, Text)),
        _ if process || resource => None,
        "tag" => Some((7, Text)),
        _ if ty == "IFCTYPEPRODUCT" => None,
        "operationtype" if ty == "IFCDOORSTYLE" => Some((8, Enum)),
        "constructiontype" if ty == "IFCDOORSTYLE" => Some((9, Enum)),
        "constructiontype" if ty == "IFCWINDOWSTYLE" => Some((8, Enum)),
        "operationtype" if ty == "IFCWINDOWSTYLE" => Some((9, Enum)),
        _ if ty == "IFCDOORSTYLE" || ty == "IFCWINDOWSTYLE" => None,
        "elementtype" => Some((8, Text)),
        "predefinedtype" => table_slot(ty, n, schema),
        _ => None,
    }
}

/// Index and kind of the attribute `name` (any case, `_` ignored) of the
/// upper-case entity `ty` of `family` (see [`family`]), or `None` when the
/// entity has no such attribute (or it is not known by name).
pub fn attribute(ty: &str, family: Family, name: &str, schema: Schema) -> Option<(usize, AttrKind)> {
    use AttrKind::*;
    use Family as F;
    let n = name.to_ascii_lowercase().replace('_', "");
    let ifc4 = schema == Schema::Ifc4;
    let rooted = matches!(family, F::Root | F::Object | F::Context | F::Spatial | F::Element | F::TypeObject);
    if rooted {
        match n.as_str() {
            "globalid" => return Some((0, Guid)),
            "ownerhistory" => return Some((1, Any)),
            "name" => return Some((2, Text)),
            "description" => return Some((3, Text)),
            _ => {}
        }
    }
    if matches!(family, F::Object | F::Context | F::Spatial | F::Element) && n == "objecttype" {
        return Some((4, Text));
    }
    match family {
        F::Context => match n.as_str() {
            "longname" => Some((5, Text)),
            "phase" => Some((6, Text)),
            _ => None,
        },
        F::Spatial => spatial_attribute(ty, &n, schema),
        F::Element => match n.as_str() {
            "tag" => Some((7, Text)),
            "predefinedtype" | "overallheight" | "overallwidth" => table_slot(ty, &n, schema),
            _ => None,
        },
        F::TypeObject => type_object_attribute(ty, &n, schema),
        F::Property => match n.as_str() {
            "name" => Some((0, Text)),
            "description" | "specification" => Some((1, Text)),
            "nominalvalue" if ty == "IFCPROPERTYSINGLEVALUE" => Some((2, Any)),
            _ => None,
        },
        F::Quantity => match n.as_str() {
            "name" => Some((0, Text)),
            "description" => Some((1, Text)),
            _ => None,
        },
        F::Material => match n.as_str() {
            "name" => Some((0, Text)),
            "description" if ifc4 => Some((1, Text)),
            "category" if ifc4 => Some((2, Text)),
            _ => None,
        },
        F::Classification => match n.as_str() {
            "source" => Some((0, Text)),
            "edition" => Some((1, Text)),
            "name" => Some((3, Text)),
            "description" if ifc4 => Some((4, Text)),
            _ => None,
        },
        F::Root | F::Object | F::Other => None,
    }
}

/// The attribute names [`attribute`] knows for this entity (for messages).
pub fn attribute_names(ty: &str, family: Family, schema: Schema) -> Vec<&'static str> {
    const ALL: &[&str] = &[
        "GlobalId", "OwnerHistory", "Name", "Description", "ObjectType", "ApplicableOccurrence", "LongName", "Phase", "Tag", "ElementType",
        "Identification", "LongDescription", "ProcessType", "ResourceType", "OperationType", "ConstructionType", "CompositionType", "PredefinedType",
        "InteriorOrExteriorSpace", "Elevation", "ElevationOfRefHeight", "ElevationOfTerrain", "RefElevation", "LandTitleNumber", "ElevationWithFlooring",
        "OverallHeight", "OverallWidth", "NominalValue", "Category", "Source", "Edition",
    ];
    ALL.iter().copied().filter(|n| attribute(ty, family, n, schema).is_some()).collect()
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
        assert_eq!(attribute_names("IFCPROPERTYSET", Family::Root, Schema::Ifc4), ["GlobalId", "OwnerHistory", "Name", "Description"]);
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
        assert_eq!(Schema::parse("IFC4X3"), None);
        assert!(classes().all(|c| c.starts_with("IFC")));
    }
}
