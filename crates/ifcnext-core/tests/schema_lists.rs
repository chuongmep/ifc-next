//! The entity lists the core keeps by hand, checked against the complete
//! schema tables of `ifcnext-write`.

use ifcnext_core::types::{ifc2x3_stand_in, is_opening, is_spatial, IFC2X3_STAND_INS};
use ifcnext_write::schema::resolve;
use ifcnext_write::schema::tables::{all, ifc2x3, ifc4};
use ifcnext_write::Schema;

#[test]
fn spatial_elements_and_openings_are_complete() {
    for t in all() {
        for ty in t.names().filter(|ty| t.is_concrete(ty)) {
            let spatial = t.is_a(ty, "IFCSPATIALELEMENT") || t.is_a(ty, "IFCSPATIALSTRUCTUREELEMENT");
            assert_eq!(is_spatial(ty), spatial, "{ty}");
            assert_eq!(is_opening(ty), t.is_a(ty, "IFCFEATUREELEMENTSUBTRACTION"), "{ty}");
        }
    }
}

/// The IFC2X3 stand-ins are the mapping table of buildingSMART's IDS: every
/// furniture and building service class IFC2X3 has only as a type object.
#[test]
fn stand_ins_are_complete() {
    // the IDS table names a type for this one that IFC2X3 does not have
    let board = "IFCELECTRICDISTRIBUTIONBOARD";
    for (class, occurrence, ty) in IFC2X3_STAND_INS.iter().filter(|row| row.0 != board) {
        assert!(!ifc2x3().has(class) && ifc2x3().has(occurrence) && ifc2x3().has(ty), "{class}");
        // the writer writes the class as the queries read it
        let (def, kept) = resolve(class, Schema::Ifc2x3);
        assert_eq!((def.entity, def.ty.as_ref().map(|t| t.0), kept), (*occurrence, Some(*ty), true), "{class}");
    }
    let covered = |ty: &str| ifc2x3().is_a(ty, "IFCDISTRIBUTIONELEMENTTYPE") || ifc2x3().is_a(ty, "IFCFURNISHINGELEMENTTYPE");
    for class in ifc4().names().filter(|c| ifc4().is_concrete(c) && !ifc2x3().has(c) && *c != board) {
        assert_eq!(ifc2x3_stand_in(class).is_some(), covered(&format!("{class}TYPE")), "{class}");
    }
}
