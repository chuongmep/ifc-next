//! Argument positions (0-based) of the entities the editor reads or changes
//! in their raw form.

/// IfcRelDefinesByProperties: the property definitions (one, or an IFC4 list).
pub(crate) const REL_DEFS: usize = 5;
/// IfcRelDecomposes (aggregates, nests), IfcRelVoidsElement and
/// IfcRelFillsElement: the whole (element, host, opening)...
pub(crate) const REL_RELATING: usize = 4;
/// ...and its parts (the opening, the filling element).
pub(crate) const REL_RELATED: usize = 5;

/// IfcProduct: ObjectPlacement.
pub(crate) const PRODUCT_PLACEMENT: usize = 5;
/// IfcProduct: Representation (an IfcProductDefinitionShape).
pub(crate) const PRODUCT_SHAPE: usize = 6;
/// IfcLocalPlacement: PlacementRelTo.
pub(crate) const PLACEMENT_RELATIVE_TO: usize = 0;
