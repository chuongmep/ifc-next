//! Argument positions (0-based) of the entities the editor reads or changes
//! in their raw form.

/// IfcRoot: GlobalId.
pub(crate) const ROOT_GUID: usize = 0;
/// IfcRoot: OwnerHistory.
pub(crate) const ROOT_OWNER_HISTORY: usize = 1;
/// IfcRoot: Name.
pub(crate) const ROOT_NAME: usize = 2;

/// IfcRelDefines*, IfcRelAssociates* and IfcRelContainedInSpatialStructure:
/// the related objects...
pub(crate) const REL_OBJECTS: usize = 4;
/// ...and what relates them: the property definitions (one, or an IFC4
/// list), the type, the material or the spatial structure.
pub(crate) const REL_DEFS: usize = 5;
/// IfcRelDecomposes (aggregates, nests), IfcRelVoidsElement and
/// IfcRelFillsElement: the whole (element, host, opening)...
pub(crate) const REL_RELATING: usize = 4;
/// ...and its parts (the parts, the opening, the filling element). The same for
/// what is added to an element (IfcRelProjectsElement, IfcRelAdheresToElement).
/// IfcRelConnectsPortToElement has them the other way round: the port, then the element.
pub(crate) const REL_RELATED: usize = 5;

/// IfcTypeObject: HasPropertySets (the sets the type gives its occurrences).
pub(crate) const TYPE_PSETS: usize = 5;

/// IfcProduct: ObjectPlacement.
pub(crate) const PRODUCT_PLACEMENT: usize = 5;
/// IfcProduct: Representation (an IfcProductDefinitionShape).
pub(crate) const PRODUCT_SHAPE: usize = 6;
/// `IfcProductDefinitionShape.Representations`.
pub(crate) const SHAPE_REPRESENTATIONS: usize = 2;
/// IfcLocalPlacement: PlacementRelTo.
pub(crate) const PLACEMENT_RELATIVE_TO: usize = 0;

/// IfcProperty, IfcPhysicalQuantity and IfcMaterial: Name.
pub(crate) const NAME: usize = 0;
/// IfcPropertySingleValue: NominalValue.
pub(crate) const NOMINAL_VALUE: usize = 2;
/// IfcQuantityLength, IfcQuantityArea, ...: the value.
pub(crate) const QUANTITY_VALUE: usize = 3;

/// IfcGeometricRepresentationContext: ContextIdentifier.
pub(crate) const CONTEXT_IDENTIFIER: usize = 0;
/// IfcGeometricRepresentationContext: ContextType.
pub(crate) const CONTEXT_TYPE: usize = 1;

/// IfcProject: UnitsInContext (an IfcUnitAssignment).
pub(crate) const PROJECT_UNITS: usize = 8;
/// IfcUnitAssignment: Units.
pub(crate) const ASSIGNED_UNITS: usize = 0;
/// IfcNamedUnit: UnitType.
pub(crate) const UNIT_TYPE: usize = 1;
/// IfcSIUnit: Prefix.
pub(crate) const SI_PREFIX: usize = 2;
/// IfcConversionBasedUnit: Name.
pub(crate) const CONVERSION_NAME: usize = 2;
