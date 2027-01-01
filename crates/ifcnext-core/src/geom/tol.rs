//! Named geometric tolerances of the kernel, in one place.
//!
//! The values were tuned against real models: the mesh output depends on
//! them bit for bit, so change one only together with a regression test.

use std::f64::consts::TAU;

/// Base geometric tolerance in metres; [`super::Kernel::eps`] is this in
/// model units (see [`model_eps`]).
pub(crate) const EPS_M: f64 = 1e-6;

/// Weld tolerance for the parts of a product, in metres (see [`part_weld_eps`]).
pub(crate) const PART_WELD_M: f64 = 1e-5;

/// [`EPS_M`] in model units (`length_unit`: metres per model unit).
pub(crate) fn model_eps(length_unit: f64) -> f64 {
    EPS_M / length_unit
}

/// Weld tolerance for whole product parts (before and after openings), in
/// model units.
pub(crate) fn part_weld_eps(length_unit: f64) -> f64 {
    PART_WELD_M / length_unit
}

/// Weld tolerance for exporter-made faces (breps, face sets) and for
/// boolean operands that are not boolean results: ten times the kernel eps.
pub(crate) fn item_weld_eps(eps: f64) -> f64 {
    eps * 10.0
}

/// Weld tolerance that joins only points written with the same coordinates:
/// a millionth of the kernel eps.
pub(crate) fn written_weld_eps(eps: f64) -> f64 {
    eps * 1e-6
}

/// How far beside a face of the first operand of a boolean a face of the
/// second is still meant to lie in it (`weld_eps`: the weld tolerance of the
/// meshes, 0.01 mm): 0.05 mm.
pub(crate) fn snap(weld_eps: f64) -> f64 {
    weld_eps * 5.0
}

/// The widest crack in the skin of a solid that is taken for closed
/// (`weld_eps`: the weld tolerance of the mesh, 0.01 mm): 1 mm.
pub(crate) fn crack(weld_eps: f64) -> f64 {
    weld_eps * 100.0
}

/// BSP plane-side tolerance of a boolean whose larger operand has bounding
/// box diagonal `diag` (relative, with a floor for tiny operands).
pub(crate) fn bsp_eps(diag: f64) -> f64 {
    1e-7 * diag.max(1e-3)
}

/// Weld after a boolean: only rounding-level duplicates of the BSP
/// tolerance `bsp_eps` (a coarser weld collapses sliver fragments).
pub(crate) fn bsp_weld_eps(bsp_eps: f64) -> f64 {
    bsp_eps * 1e-2
}

/// Weld and T-junction tolerance of [`super::repair`] for a mesh whose
/// bounding box diagonal is `diag`.
pub(crate) fn repair_eps(diag: f64) -> f64 {
    1e-9 * diag.max(1e-3)
}

/// A triangle of a boolean result thinner than this is rounding: a few times
/// [`bsp_eps`], as each cut adds its own.
pub(crate) fn needle(diag: f64) -> f64 {
    10.0 * bsp_eps(diag)
}

/// Consecutive sweep path points closer than this are merged; a path whose
/// ends are this close is closed.
pub(crate) const PATH_POINT_EPS: f64 = 1e-9;

/// Points closer than this are the same point (curve and loop dedup).
pub(crate) const COINCIDENT: f64 = 1e-12;

/// Vectors shorter than this have no direction ([`crate::math::V3::normalized`]).
pub(crate) const MIN_NORM_LEN: f64 = 1e-12;

/// A plane-angle unit this close to 1 is radians.
pub(crate) const RADIAN_UNIT_EPS: f64 = 1e-9;

/// Largest magnitude taken as radians in a radian model: beyond a full turn
/// (plus slack) the value was written in degrees by the exporter.
pub(crate) const MAX_RADIANS: f64 = TAU + 1e-3;
