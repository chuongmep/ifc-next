//! Kinds of entity types. Names are upper case, as [`crate::Model::type_of`] gives them.

/// Subtypes of IfcSpatialElement (IFC2X3 to IFC4X3): their attribute 7 is
/// LongName, not Tag.
pub fn is_spatial(upper: &str) -> bool {
    matches!(
        upper,
        "IFCSITE"
            | "IFCBUILDING"
            | "IFCBUILDINGSTOREY"
            | "IFCSPACE"
            | "IFCSPATIALZONE"
            | "IFCEXTERNALSPATIALELEMENT"
            | "IFCSPATIALELEMENT"
            | "IFCSPATIALSTRUCTUREELEMENT"
            | "IFCFACILITY"
            | "IFCFACILITYPART"
            | "IFCFACILITYPARTCOMMON"
            | "IFCBRIDGE"
            | "IFCBRIDGEPART"
            | "IFCROAD"
            | "IFCROADPART"
            | "IFCRAILWAY"
            | "IFCRAILWAYPART"
            | "IFCTUNNEL"
            | "IFCTUNNELPART"
            | "IFCMARINEFACILITY"
            | "IFCMARINEPART"
    )
}

/// Openings: volumes taken out of an element, which IFC attaches to it with
/// IfcRelVoidsElement.
pub fn is_opening(upper: &str) -> bool {
    matches!(upper, "IFCOPENINGELEMENT" | "IFCOPENINGSTANDARDCASE" | "IFCVOIDINGFEATURE")
}

/// Whether a product of this type is a physical thing: not spatial structure,
/// an opening, a port, an annotation, a grid or a virtual element.
pub fn is_physical(upper: &str) -> bool {
    !(is_spatial(upper) || is_opening(upper) || matches!(upper, "IFCPORT" | "IFCDISTRIBUTIONPORT" | "IFCANNOTATION" | "IFCGRID" | "IFCVIRTUALELEMENT"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_products() {
        for t in ["IFCWALL", "IFCDOOR", "IFCPIPESEGMENT", "IFCBUILDINGELEMENTPART", "IFCELEMENTASSEMBLY"] {
            assert!(is_physical(t), "{t}");
        }
        for t in ["IFCSITE", "IFCSPACE", "IFCBRIDGE", "IFCBRIDGEPART", "IFCFACILITYPARTCOMMON", "IFCOPENINGELEMENT", "IFCDISTRIBUTIONPORT", "IFCGRID"] {
            assert!(!is_physical(t), "{t}");
        }
    }
}
