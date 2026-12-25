//! Positions (0-based) of the IFC attributes the crate reads, and the
//! spatial relationships it follows. They are identical in IFC2X3, IFC4 and
//! IFC4X3.

use crate::Value;

// ------------------------------------------------------------ rooted objects

/// `IfcRoot.GlobalId`.
pub(crate) const GLOBAL_ID: usize = 0;
/// `IfcRoot.Name`.
pub(crate) const NAME: usize = 2;
/// `IfcRoot.Description`.
pub(crate) const DESCRIPTION: usize = 3;
/// `IfcObject.ObjectType`.
pub(crate) const OBJECT_TYPE: usize = 4;
/// `IfcProduct.ObjectPlacement`.
pub(crate) const OBJECT_PLACEMENT: usize = 5;
/// `IfcElement.Tag` (`LongName` on spatial elements).
pub(crate) const TAG: usize = 7;
/// `IfcProxy.Tag` (after `ProxyType`).
pub(crate) const PROXY_TAG: usize = 8;
/// Length of an `IfcRoot` GlobalId.
pub(crate) const GLOBAL_ID_LEN: usize = 22;

/// The text of argument `i`; `None` when it is missing, unset or not a string.
pub(crate) fn text(a: &[Value], i: usize) -> Option<String> {
    a.get(i)?.as_str().map(|s| s.into_owned())
}

/// Whether the arguments `a` start with a valid GlobalId.
pub(crate) fn has_global_id(a: &[Value]) -> bool {
    a.first().and_then(|v| v.as_str()).is_some_and(|s| s.len() == GLOBAL_ID_LEN)
}

/// Whether the arguments `a` are laid out like an object's, its GlobalId valid
/// or not: GlobalId, OwnerHistory, Name, Description and one more. Tells an
/// object with a broken GlobalId from entities that never have one.
pub(crate) fn looks_like_object(a: &[Value]) -> bool {
    let text = |v: &Value| v.is_null() || v.as_str().is_some();
    a.len() >= 5 && text(&a[GLOBAL_ID]) && (a[1].is_null() || a[1].as_ref().is_some()) && text(&a[NAME]) && text(&a[DESCRIPTION])
}

// ------------------------------------------------------------- relationships

/// `RelatedObjects` / `RelatedElements` of relationships that list the
/// related side first (`IfcRelDefinesBy*`, `IfcRelAssociates*`,
/// `IfcRelContainedInSpatialStructure`).
pub(crate) const REL_RELATED: usize = 4;
/// `RelatingType` / `RelatingMaterial` / `RelatingStructure` /
/// `RelatingPropertyDefinition` of those relationships.
pub(crate) const REL_RELATING: usize = 5;
/// `IfcRelDecomposes.RelatingObject` (`IfcRelAggregates`, `IfcRelNests`).
pub(crate) const DECOMPOSES_RELATING: usize = 4;
/// `IfcRelDecomposes.RelatedObjects`.
pub(crate) const DECOMPOSES_RELATED: usize = 5;

/// A relationship type with the positions of its parent (one reference)
/// and children (a list of references).
#[derive(Clone, Copy, Debug)]
pub(crate) struct RelSpec {
    /// Upper-case entity type.
    pub ty: &'static str,
    /// Attribute holding the single parent / relating reference.
    pub parent: usize,
    /// Attribute holding the list of children / related references.
    pub children: usize,
}

/// `IfcRelAggregates`: whole (parent) and parts.
pub(crate) const AGGREGATES: RelSpec = RelSpec { ty: "IFCRELAGGREGATES", parent: DECOMPOSES_RELATING, children: DECOMPOSES_RELATED };
/// `IfcRelNests`: host (parent) and nested objects.
pub(crate) const NESTS: RelSpec = RelSpec { ty: "IFCRELNESTS", parent: DECOMPOSES_RELATING, children: DECOMPOSES_RELATED };
/// `IfcRelContainedInSpatialStructure`: spatial structure and elements.
pub(crate) const CONTAINED: RelSpec = RelSpec { ty: "IFCRELCONTAINEDINSPATIALSTRUCTURE", parent: REL_RELATING, children: REL_RELATED };
/// `IfcRelDefinesByType`: type object and its occurrences.
pub(crate) const DEFINES_BY_TYPE: RelSpec = RelSpec { ty: "IFCRELDEFINESBYTYPE", parent: REL_RELATING, children: REL_RELATED };
/// `IfcRelDefinesByProperties`: property definition(s) and objects.
pub(crate) const DEFINES_BY_PROPERTIES: RelSpec = RelSpec { ty: "IFCRELDEFINESBYPROPERTIES", parent: REL_RELATING, children: REL_RELATED };
/// `IfcRelAssociatesMaterial`: material selection and objects.
pub(crate) const ASSOCIATES_MATERIAL: RelSpec = RelSpec { ty: "IFCRELASSOCIATESMATERIAL", parent: REL_RELATING, children: REL_RELATED };

/// Relationships that build the spatial / decomposition tree.
pub(crate) const SPATIAL_RELS: [RelSpec; 3] = [AGGREGATES, NESTS, CONTAINED];

// ------------------------------------------------------------- properties

/// `IfcTypeObject.HasPropertySets`.
pub(crate) const TYPE_PSETS: usize = 5;
/// `IfcPropertySet.HasProperties`.
pub(crate) const PSET_PROPS: usize = 4;
/// `IfcElementQuantity.Quantities`.
pub(crate) const QTO_QUANTITIES: usize = 5;
/// `IfcProperty.Name` / `IfcPhysicalQuantity.Name`.
pub(crate) const PROP_NAME: usize = 0;
/// `NominalValue` / `EnumerationValues` / `ListValues` of single,
/// enumerated and list values.
pub(crate) const PROP_VALUE: usize = 2;
/// `IfcPropertyBoundedValue.UpperBoundValue`.
pub(crate) const BOUNDED_UPPER: usize = 2;
/// `IfcPropertyBoundedValue.LowerBoundValue`.
pub(crate) const BOUNDED_LOWER: usize = 3;
/// `IfcPropertyBoundedValue.SetPointValue` (IFC4 on).
pub(crate) const BOUNDED_SET_POINT: usize = 5;
/// `IfcPropertyTableValue.DefinedValues`.
pub(crate) const TABLE_DEFINED: usize = 3;
/// `IfcPropertyReferenceValue.PropertyReference`.
pub(crate) const PROP_REFERENCE: usize = 3;
/// How many attributes `IfcRoot` has: those of its subtypes follow them.
pub(crate) const ROOT_ATTRIBUTES: usize = 4;
/// The value of an `IfcQuantity*` (after `Unit`).
pub(crate) const QUANTITY_VALUE: usize = 3;

// --------------------------------------------------------------- materials

/// `IfcMaterial.Name`.
pub(crate) const MATERIAL_NAME: usize = 0;
/// `ForLayerSet` / `ForProfileSet` of the material set usages.
pub(crate) const MATERIAL_USAGE_SET: usize = 0;
/// `IfcMaterialLayerSet.MaterialLayers`, `IfcMaterialList.Materials`.
pub(crate) const MATERIAL_LAYERS: usize = 0;
/// `IfcMaterialLayer.Material`.
pub(crate) const MATERIAL_LAYER_MATERIAL: usize = 0;
/// `IfcMaterialProfileSet.MaterialProfiles`,
/// `IfcMaterialConstituentSet.MaterialConstituents`.
pub(crate) const MATERIAL_SET_ITEMS: usize = 2;
/// `IfcMaterialProfile.Material`, `IfcMaterialConstituent.Material`.
pub(crate) const MATERIAL_PART_MATERIAL: usize = 2;
