//! Small f64 vector / affine transform library.

use std::f64::consts::{PI, TAU};
use std::ops::{Add, AddAssign, Mul, Neg, Sub};

/// 3D vector or point.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct V3 {
    /// X component.
    pub x: f64,
    /// Y component.
    pub y: f64,
    /// Z component.
    pub z: f64,
}

/// Shorthand constructor for [`V3`].
#[inline]
pub const fn v3(x: f64, y: f64, z: f64) -> V3 {
    V3 { x, y, z }
}

impl V3 {
    /// The zero vector.
    pub const ZERO: V3 = v3(0., 0., 0.);
    /// Unit X axis.
    pub const X: V3 = v3(1., 0., 0.);
    /// Unit Y axis.
    pub const Y: V3 = v3(0., 1., 0.);
    /// Unit Z axis.
    pub const Z: V3 = v3(0., 0., 1.);

    /// Dot product.
    #[inline]
    pub fn dot(self, o: V3) -> f64 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    /// Cross product.
    #[inline]
    pub fn cross(self, o: V3) -> V3 {
        v3(self.y * o.z - self.z * o.y, self.z * o.x - self.x * o.z, self.x * o.y - self.y * o.x)
    }
    /// Euclidean length.
    #[inline]
    pub fn len(self) -> f64 {
        self.dot(self).sqrt()
    }
    /// Unit vector, or `None` for (near) zero vectors.
    #[inline]
    pub fn normalized(self) -> Option<V3> {
        let l = self.len();
        (l > crate::geom::tol::MIN_NORM_LEN && l.is_finite()).then(|| self * (1.0 / l))
    }
    /// Component-wise minimum.
    #[inline]
    pub fn min(self, o: V3) -> V3 {
        v3(self.x.min(o.x), self.y.min(o.y), self.z.min(o.z))
    }
    /// Component-wise maximum.
    #[inline]
    pub fn max(self, o: V3) -> V3 {
        v3(self.x.max(o.x), self.y.max(o.y), self.z.max(o.z))
    }
    /// Linear interpolation: `self` at `t = 0`, `o` at `t = 1`.
    #[inline]
    pub fn lerp(self, o: V3, t: f64) -> V3 {
        self + (o - self) * t
    }
    /// Whether all components are finite.
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }
    /// Any unit vector perpendicular to `self` (assumed unit length).
    pub fn any_perp(self) -> V3 {
        let a = if self.x.abs() < 0.9 { V3::X } else { V3::Y };
        self.cross(a).normalized().unwrap_or(V3::Y)
    }
    /// Components as `f32`.
    pub fn to_f32(self) -> [f32; 3] {
        [self.x as f32, self.y as f32, self.z as f32]
    }
}

impl Add for V3 {
    type Output = V3;
    #[inline]
    fn add(self, o: V3) -> V3 {
        v3(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}
impl AddAssign for V3 {
    #[inline]
    fn add_assign(&mut self, o: V3) {
        *self = *self + o;
    }
}
impl Sub for V3 {
    type Output = V3;
    #[inline]
    fn sub(self, o: V3) -> V3 {
        v3(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}
impl Mul<f64> for V3 {
    type Output = V3;
    #[inline]
    fn mul(self, s: f64) -> V3 {
        v3(self.x * s, self.y * s, self.z * s)
    }
}
impl Neg for V3 {
    type Output = V3;
    #[inline]
    fn neg(self) -> V3 {
        v3(-self.x, -self.y, -self.z)
    }
}

/// Affine transform stored as columns: `p' = x*p.x + y*p.y + z*p.z + t`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    /// Image of the X axis (first column).
    pub x: V3,
    /// Image of the Y axis (second column).
    pub y: V3,
    /// Image of the Z axis (third column).
    pub z: V3,
    /// Translation.
    pub t: V3,
}

impl Default for Transform {
    fn default() -> Self {
        Transform::IDENTITY
    }
}

impl Transform {
    /// The identity transform.
    pub const IDENTITY: Transform = Transform { x: V3::X, y: V3::Y, z: V3::Z, t: V3::ZERO };

    /// Pure translation by `t`.
    pub fn translate(t: V3) -> Transform {
        Transform { t, ..Transform::IDENTITY }
    }
    /// Uniform scale by `s` about the origin.
    pub fn scale(s: f64) -> Transform {
        Transform { x: V3::X * s, y: V3::Y * s, z: V3::Z * s, t: V3::ZERO }
    }
    /// Rotation of `angle` radians about the unit axis `a` through `o`.
    pub fn rotate(o: V3, a: V3, angle: f64) -> Transform {
        let (s, c) = angle.sin_cos();
        let r = |v: V3| v * c + a.cross(v) * s + a * (a.dot(v) * (1.0 - c));
        let mut t = Transform { x: r(V3::X), y: r(V3::Y), z: r(V3::Z), t: V3::ZERO };
        t.t = o - t.direction(o);
        t
    }
    /// Transform a direction (no translation).
    #[inline]
    pub fn direction(&self, v: V3) -> V3 {
        self.x * v.x + self.y * v.y + self.z * v.z
    }
    /// Transform a point.
    #[inline]
    pub fn point(&self, p: V3) -> V3 {
        self.direction(p) + self.t
    }
    /// `self ∘ o` (apply `o` first).
    pub fn mul(&self, o: &Transform) -> Transform {
        Transform { x: self.direction(o.x), y: self.direction(o.y), z: self.direction(o.z), t: self.point(o.t) }
    }
    /// Determinant of the linear part (negative for mirroring transforms).
    pub fn det(&self) -> f64 {
        self.x.dot(self.y.cross(self.z))
    }
    /// Inverse transform, or `None` when singular.
    pub fn inverse(&self) -> Option<Transform> {
        let d = self.det();
        if d.abs() < 1e-300 || !d.is_finite() {
            return None;
        }
        let r0 = self.y.cross(self.z) * (1.0 / d);
        let r1 = self.z.cross(self.x) * (1.0 / d);
        let r2 = self.x.cross(self.y) * (1.0 / d);
        // rows r0..r2 form the inverse 3x3; transpose into columns
        let x = v3(r0.x, r1.x, r2.x);
        let y = v3(r0.y, r1.y, r2.y);
        let z = v3(r0.z, r1.z, r2.z);
        let inv = Transform { x, y, z, t: V3::ZERO };
        Some(Transform { t: -inv.direction(self.t), ..inv })
    }
    /// Uniform scale factor estimate (cube root of |det|).
    pub fn scale_factor(&self) -> f64 {
        self.det().abs().cbrt()
    }
    /// Whether this is exactly the identity.
    pub fn is_identity(&self) -> bool {
        *self == Transform::IDENTITY
    }
    /// Column-major 4x4 matrix (glTF / OpenGL order).
    pub fn to_cols(&self) -> [f64; 16] {
        let (x, y, z, t) = (self.x, self.y, self.z, self.t);
        [x.x, x.y, x.z, 0., y.x, y.y, y.z, 0., z.x, z.y, z.z, 0., t.x, t.y, t.z, 1.]
    }
}

/// Angle difference wrapped into `[-π, π)` (closed form: safe for any input).
pub fn wrap_pi(d: f64) -> f64 {
    (d + PI).rem_euclid(TAU) - PI
}

/// `t` shifted by whole turns to lie within π of `prev` (so a sequence of
/// angles from `atan2` keeps increasing or decreasing smoothly). Steps one
/// turn at a time, meant for nearby angles; `unwrap_angle(d, 0.0)` brings a
/// difference into `[-π, π]`. Non-finite input is returned unchanged.
pub fn unwrap_angle(mut t: f64, prev: f64) -> f64 {
    if !(t - prev).is_finite() {
        return t;
    }
    while t - prev > PI {
        t -= TAU;
    }
    while prev - t > PI {
        t += TAU;
    }
    t
}

/// A sequence of angles unwrapped one after the other with [`unwrap_angle`].
pub fn unwrap_angles(angles: impl IntoIterator<Item = f64>) -> Vec<f64> {
    let it = angles.into_iter();
    let mut out: Vec<f64> = Vec::with_capacity(it.size_hint().0);
    for t in it {
        out.push(match out.last() {
            Some(&pv) => unwrap_angle(t, pv),
            None => t,
        });
    }
    out
}

/// Build an orthonormal right-handed frame from an optional Z axis and an
/// optional reference X direction. Degenerate / parallel inputs are repaired
/// (Gram–Schmidt) instead of producing NaNs.
pub fn frame(origin: V3, z: Option<V3>, xref: Option<V3>) -> Transform {
    let z = z.and_then(V3::normalized).unwrap_or(V3::Z);
    let x = xref
        .and_then(|r| (r - z * r.dot(z)).normalized())
        .unwrap_or_else(|| {
            // IFC default: project (1,0,0); if parallel to z use (0,1,0)... per IfcFirstProjAxis
            let d = if (z - V3::X).len() < 1e-9 || (z + V3::X).len() < 1e-9 { V3::Y } else { V3::X };
            (d - z * d.dot(z)).normalized().unwrap_or_else(|| z.any_perp())
        });
    let y = z.cross(x);
    Transform { x, y, z, t: origin }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: V3, b: V3) -> bool {
        (a - b).len() < 1e-9
    }

    #[test]
    fn vectors() {
        assert_eq!(V3::X.cross(V3::Y), V3::Z);
        assert_eq!(v3(3., 4., 0.).len(), 5.0);
        assert!(V3::ZERO.normalized().is_none());
        let p = v3(0.3, 0.2, 0.9).normalized().unwrap();
        assert!(p.any_perp().dot(p).abs() < 1e-12);
    }

    #[test]
    fn transforms() {
        let r = Transform::rotate(V3::ZERO, V3::Z, std::f64::consts::FRAC_PI_2);
        assert!(close(r.point(V3::X), V3::Y));
        let t = Transform::translate(v3(1., 2., 3.)).mul(&r);
        assert!(close(t.point(V3::X), v3(1., 3., 3.)));
        let inv = t.inverse().unwrap();
        assert!(close(inv.point(t.point(v3(5., -2., 7.))), v3(5., -2., 7.)));
        assert!((Transform::scale(2.0).det() - 8.0).abs() < 1e-12);
        let ro = Transform::rotate(v3(1., 0., 0.), V3::Z, std::f64::consts::PI);
        assert!(close(ro.point(V3::ZERO), v3(2., 0., 0.)));
    }

    #[test]
    fn angles() {
        assert_eq!(unwrap_angles([3.0, -3.0, 3.0]), [3.0, -3.0 + TAU, 3.0]);
        assert_eq!(unwrap_angle(7.0, 0.0), 7.0 - TAU);
        assert_eq!(unwrap_angle(-7.0, 0.0), -7.0 + TAU);
        assert_eq!(unwrap_angle(f64::INFINITY, 0.0), f64::INFINITY);
        assert!((wrap_pi(3.0 * PI) + PI).abs() < 1e-12);
        assert_eq!(wrap_pi(0.5), 0.5);
    }

    #[test]
    fn frames_are_repaired() {
        // non-orthogonal ref direction is orthogonalised
        let f = frame(V3::ZERO, Some(V3::Z), Some(v3(1., 0., 1.)));
        assert!(close(f.x, V3::X) && close(f.y, V3::Y));
        // ref parallel to axis falls back to a valid frame
        let g = frame(V3::ZERO, Some(V3::X), Some(V3::X));
        assert!((g.det() - 1.0).abs() < 1e-9);
        assert!(close(g.z, V3::X));
        // zero axis -> default Z
        let h = frame(V3::ZERO, Some(V3::ZERO), None);
        assert!(h.is_identity());
    }
}
