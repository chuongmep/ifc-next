//! `ifcnext-write` — a streaming IFC2X3 / IFC4 / IFC4X3 STEP writer.
//!
//! Host applications (Revit, ArchiCAD, Blender, ...) hand over what they
//! know: storeys, elements with placements, triangle meshes or profile
//! extrusions, types, materials, property sets and quantities. Every entity
//! is written to the output as soon as it is added, so memory stays bounded:
//! the writer only remembers ids (8 bytes per element) for the relationship
//! entities written by [`Writer::finish`].
//!
//! Geometry is written as `IfcTriangulatedFaceSet` (IFC4, IFC4X3) or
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

macro_rules! bail {
    ($($t:tt)*) => { return Err($crate::Error::refused(format!($($t)*))) };
}

#[cfg(feature = "json")]
pub mod args;
pub mod atomic;
pub mod calendar;
mod error;
pub mod guid;
#[cfg(feature = "json")]
pub mod json;
#[cfg(feature = "json")]
mod keys;
pub mod layout;
mod model;
pub mod names;
mod placement;
pub mod schema;
#[cfg(feature = "json")]
pub mod shapes;
pub mod step;
mod units;
mod writer;

pub use error::{Error, ErrorKind, Result};
pub use model::{
    Base, BaseStorey, ElementDef, Extrusion, Id, Mesh, OpeningDef, Options, Profile, PropValue, PropertySet, QuantityKind, QuantitySet, Relations, Rgba, StoreyDef, Summary,
    TypeDef,
};
pub use placement::Placement;
pub use schema::Schema;
pub use units::LengthUnit;
pub use writer::{ExternalCheck, GuidCheck, Role, Writer};
