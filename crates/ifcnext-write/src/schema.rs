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

#[cfg(test)]
mod tests {
    use super::*;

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
