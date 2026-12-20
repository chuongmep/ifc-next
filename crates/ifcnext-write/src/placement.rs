//! Rigid placements and the vector helpers they need.

use crate::{Error, Result};

/// A rigid placement: origin plus X and Z axes (orthonormalised on write).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// Origin, in the project length unit.
    pub origin: [f64; 3],
    /// X axis direction.
    pub x_axis: [f64; 3],
    /// Z axis direction.
    pub z_axis: [f64; 3],
}

impl Default for Placement {
    fn default() -> Self {
        Placement { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], z_axis: [0.0, 0.0, 1.0] }
    }
}

pub(crate) fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub(crate) fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
pub(crate) fn norm(a: [f64; 3]) -> Option<[f64; 3]> {
    let l = dot(a, a).sqrt();
    (l > 1e-12 && l.is_finite()).then(|| [a[0] / l, a[1] / l, a[2] / l])
}

impl Placement {
    /// A translation to `origin` (world axes).
    pub fn at(origin: [f64; 3]) -> Placement {
        Placement { origin, ..Placement::default() }
    }
    /// From a 4x4 column-major matrix (glTF / OpenGL order). `None` when the
    /// matrix is not rigid (scale, shear, projection).
    pub fn from_matrix(m: &[f64; 16]) -> Option<Placement> {
        let x = [m[0], m[1], m[2]];
        let y = [m[4], m[5], m[6]];
        let z = [m[8], m[9], m[10]];
        let tol = 1e-6;
        let unit = |v: [f64; 3]| (dot(v, v) - 1.0).abs() < tol;
        if !(unit(x) && unit(y) && unit(z)) || dot(x, y).abs() > tol || dot(x, z).abs() > tol || dot(y, z).abs() > tol {
            return None;
        }
        if dot(cross(x, y), z) < 0.0 || m[3].abs() > tol || m[7].abs() > tol || m[11].abs() > tol || (m[15] - 1.0).abs() > tol {
            return None; // mirrored or projective
        }
        Some(Placement { origin: [m[12], m[13], m[14]], x_axis: x, z_axis: z })
    }
    /// Whether the axes are the world axes (only a translation).
    pub(crate) fn is_translation(&self) -> bool {
        self.x_axis == [1.0, 0.0, 0.0] && self.z_axis == [0.0, 0.0, 1.0]
    }
    /// `self` (a world placement) expressed in the coordinates of `parent`
    /// (another world placement).
    pub fn relative_to(&self, parent: &Placement) -> Result<Placement> {
        let d = [self.origin[0] - parent.origin[0], self.origin[1] - parent.origin[1], self.origin[2] - parent.origin[2]];
        if parent.is_translation() {
            return Ok(Placement { origin: d, ..*self });
        }
        let (px, pz) = parent.axes()?;
        let py = cross(pz, px);
        let local = |v: [f64; 3]| [dot(v, px), dot(v, py), dot(v, pz)];
        Ok(Placement { origin: local(d), x_axis: local(self.x_axis), z_axis: local(self.z_axis) })
    }
    /// `local` (in the coordinates of `self`) as a world placement.
    pub fn compose(&self, local: &Placement) -> Result<Placement> {
        if self.is_translation() {
            let o = local.origin;
            return Ok(Placement { origin: [o[0] + self.origin[0], o[1] + self.origin[1], o[2] + self.origin[2]], ..*local });
        }
        let (px, pz) = self.axes()?;
        let py = cross(pz, px);
        let world = |v: [f64; 3]| [px[0] * v[0] + py[0] * v[1] + pz[0] * v[2], px[1] * v[0] + py[1] * v[1] + pz[1] * v[2], px[2] * v[0] + py[2] * v[1] + pz[2] * v[2]];
        let o = world(local.origin);
        Ok(Placement { origin: [o[0] + self.origin[0], o[1] + self.origin[1], o[2] + self.origin[2]], x_axis: world(local.x_axis), z_axis: world(local.z_axis) })
    }
    /// Orthonormal (x, z) axes, or an error when degenerate.
    pub(crate) fn axes(&self) -> Result<([f64; 3], [f64; 3])> {
        let z = norm(self.z_axis).ok_or_else(|| Error::refused("placement z_axis is zero"))?;
        let d = dot(self.x_axis, z);
        let x = norm([self.x_axis[0] - d * z[0], self.x_axis[1] - d * z[1], self.x_axis[2] - d * z[2]])
            .ok_or_else(|| Error::refused("placement x_axis is zero or parallel to z_axis"))?;
        if !self.origin.iter().all(|v| v.is_finite()) {
            bail!("placement origin is not finite");
        }
        Ok((x, z))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placements() {
        let m = [0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 5.0, 6.0, 7.0, 1.0];
        let p = Placement::from_matrix(&m).unwrap();
        assert_eq!(p.origin, [5.0, 6.0, 7.0]);
        assert_eq!(p.x_axis, [0.0, 1.0, 0.0]);
        let mut scaled = m;
        scaled[0] = 2.0;
        assert!(Placement::from_matrix(&scaled).is_none());
        let mut mirrored = m;
        mirrored[10] = -1.0;
        assert!(Placement::from_matrix(&mirrored).is_none());
        assert!(Placement { z_axis: [0.0; 3], ..Placement::default() }.axes().is_err());
        let (x, _) = Placement { x_axis: [1.0, 0.0, 1.0], ..Placement::default() }.axes().unwrap();
        assert_eq!(x, [1.0, 0.0, 0.0]);
    }
}
