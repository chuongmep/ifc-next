//! Points, directions and placements, and the world transform of every object
//! placement.

use super::{v3_from, ArgsExt, ItemContext, Kernel};
use crate::math::{frame, v3, Transform, V3};
use crate::tess::{offset_polyline, Sampling, P2};
use crate::{bail, FxMap, FxSet, Result, Value};
use rayon::prelude::*;

/// World transforms of all object placements, read once by [`Kernel::new`].
#[derive(Default)]
pub(super) struct Placements {
    tf: FxMap<u64, Transform>,
    /// Placements that fell back to identity (unsupported, like
    /// IfcGridPlacement, or broken), or that sit on one that did; reported
    /// as a warning of the products placed by them.
    issues: FxMap<u64, String>,
    /// Object placement of the IfcGrid each IfcGridAxis belongs to (read only
    /// when there are IfcGridPlacements).
    grids: FxMap<u64, u64>,
}

/// Where the lines `a` and `b`, given by two points each, cross: how far
/// along each of them, or `None` when they are parallel.
fn crossing(a: [P2; 2], b: [P2; 2]) -> Option<(f64, f64)> {
    let (u, w, d) = ([a[1][0] - a[0][0], a[1][1] - a[0][1]], [b[1][0] - b[0][0], b[1][1] - b[0][1]], [b[0][0] - a[0][0], b[0][1] - a[0][1]]);
    let det = u[0] * w[1] - u[1] * w[0];
    if det.abs() <= 1e-9 * u[0].hypot(u[1]) * w[0].hypot(w[1]) {
        return None;
    }
    Some(((d[0] * w[1] - d[1] * w[0]) / det, (d[0] * u[1] - d[1] * u[0]) / det))
}

/// Where polylines `a` and `b` meet, with the direction of `a` there. Grid
/// axes are often drawn too short to reach each other: past its ends a
/// polyline goes on straight, and the crossing least far past them counts.
fn meet(a: &[P2], b: &[P2]) -> Option<(P2, P2)> {
    let mut best: Option<(f64, P2, P2)> = None;
    for (i, s) in a.windows(2).enumerate() {
        for (j, t) in b.windows(2).enumerate() {
            let Some((p, q)) = crossing([s[0], s[1]], [t[0], t[1]]) else { continue };
            let past = |f: f64, first: bool, last: bool, l: f64| match f {
                f if f < 0.0 => if first || f > -1e-9 { -f * l } else { f64::INFINITY },
                f if f > 1.0 => if last || f < 1.0 + 1e-9 { (f - 1.0) * l } else { f64::INFINITY },
                _ => 0.0,
            };
            let (u, w) = ([s[1][0] - s[0][0], s[1][1] - s[0][1]], [t[1][0] - t[0][0], t[1][1] - t[0][1]]);
            let d = past(p, i == 0, i + 2 == a.len(), u[0].hypot(u[1])) + past(q, j == 0, j + 2 == b.len(), w[0].hypot(w[1]));
            if d.is_finite() && best.as_ref().is_none_or(|x| d < x.0) {
                best = Some((d, [s[0][0] + u[0] * p, s[0][1] + u[1] * p], u));
            }
        }
    }
    best.map(|(_, p, d)| (p, d))
}

/// Entities per parallel piece of the kernel's preparation.
const PREP_CHUNK: usize = 4096;

impl Kernel<'_> {
    pub(crate) fn point(&self, v: &Value) -> Result<V3> {
        let id = match v.as_ref() {
            Some(id) => id,
            None => bail!("expected point reference"),
        };
        let (ty, a) = self.type_and_args(id)?;
        if ty == "IFCPOINTBYDISTANCEEXPRESSION" {
            return Ok(self.point_on_curve(id)?.t);
        }
        Ok(v3_from(a.at(0)))
    }

    pub(crate) fn direction(&self, v: &Value) -> Option<V3> {
        let (_, a) = self.type_and_args(v.as_ref()?).ok()?;
        v3_from(a.at(0)).normalized()
    }

    /// IfcAxis2Placement2D/3D, IfcAxis1Placement, IfcAxis2PlacementLinear (or `$` → identity).
    pub(crate) fn placement(&self, v: &Value) -> Result<Transform> {
        let Some(id) = v.as_ref() else { return Ok(Transform::IDENTITY) };
        let (ty, a) = self.type_and_args(id)?;
        if ty == "IFCAXIS2PLACEMENTLINEAR" {
            return self.placement_on_curve(&a);
        }
        let o = self.point(a.at(0))?;
        Ok(match ty {
            "IFCAXIS2PLACEMENT3D" => frame(o, self.direction(a.at(1)), self.direction(a.at(2))),
            "IFCAXIS2PLACEMENT2D" => frame(o, None, self.direction(a.at(1))),
            "IFCAXIS1PLACEMENT" => frame(o, self.direction(a.at(1)), None),
            _ => bail!("unsupported placement {ty}"),
        })
    }

    /// IfcCartesianTransformationOperator2D/3D (incl. non-uniform).
    pub(crate) fn transform_op(&self, v: &Value) -> Result<Transform> {
        let Some(id) = v.as_ref() else { return Ok(Transform::IDENTITY) };
        let (ty, a) = self.type_and_args(id)?;
        let o = self.point(a.at(2))?;
        let s = a.opt_number(3).unwrap_or(1.0);
        let three = ty.contains("3D");
        let ax1 = self.direction(a.at(0));
        let ax2 = self.direction(a.at(1));
        // IfcBaseAxis: the axes may form a left-handed (mirroring) frame;
        // `Mesh::transform` reverses the winding of such placements
        let (x, y, z) = if three {
            // z = Axis3 or (0,0,1); x = IfcFirstProjAxis(z, Axis1)
            let z = self.direction(a.at(4)).unwrap_or(V3::Z);
            let f = frame(V3::ZERO, Some(z), ax1);
            // y = IfcSecondProjAxis(z, x, Axis2): Axis2, or (0,1,0), with its z
            // and x parts taken out. Its sign is kept, so it may mirror; z × x
            // only when it is degenerate
            let y = ax2.unwrap_or(V3::Y);
            let y = (y - f.z * y.dot(f.z) - f.x * y.dot(f.x)).normalized().unwrap_or(f.y);
            (f.x, y, f.z)
        } else {
            let perp = |d: V3| v3(-d.y, d.x, 0.0);
            let flat = |d: Option<V3>| d.and_then(|d| v3(d.x, d.y, 0.0).normalized());
            match (flat(ax1), flat(ax2)) {
                // x = Axis1, y = its orthogonal complement, turned to Axis2's side
                (Some(x), ax2) => {
                    let y = perp(x);
                    (x, if ax2.is_some_and(|d| d.dot(y) < 0.0) { -y } else { y }, V3::Z)
                }
                // y = Axis2, x = minus its orthogonal complement (right-handed)
                (None, Some(y)) => (-perp(y), y, V3::Z),
                (None, None) => (V3::X, V3::Y, V3::Z),
            }
        };
        let (s2, s3) = if ty.ends_with("NONUNIFORM") {
            if three {
                (a.opt_number(5).unwrap_or(s), a.opt_number(6).unwrap_or(s))
            } else {
                (a.opt_number(4).unwrap_or(s), 1.0)
            }
        } else {
            (s, if three { s } else { 1.0 })
        };
        Ok(Transform { x: x * s, y: y * s2, z: z * s3, t: o })
    }

    fn object_placement(&self, id: u64, depth: usize, memo: &mut Placements) -> Transform {
        if let Some(t) = memo.tf.get(&id) {
            return *t;
        }
        let tf = match self.object_placement_uncached(id, depth, memo) {
            Ok(tf) => tf,
            Err(e) => {
                memo.issues.insert(id, format!("placement #{id}: {e}; identity used"));
                Transform::IDENTITY
            }
        };
        memo.tf.insert(id, tf);
        tf
    }

    /// World transform of object placement `id`: its parent's (`PlacementRelTo`) times its own.
    fn object_placement_uncached(&self, id: u64, depth: usize, memo: &mut Placements) -> Result<Transform> {
        let (ty, a) = self.type_and_args(id)?;
        let local = match ty {
            "IFCLOCALPLACEMENT" => 1, // RelativePlacement
            // the CartesianPosition that some exporters add, else the place on the curve
            "IFCLINEARPLACEMENT" if a.opt_reference(2).is_some() => 2,
            "IFCLINEARPLACEMENT" => 1,
            "IFCGRIDPLACEMENT" => 0,
            _ => bail!("{ty} is not supported"),
        };
        let parent = match self.parent_placement(id) {
            Some(p) if depth < 64 => {
                let tf = self.object_placement(p, depth + 1, memo);
                // a placement on a broken parent is misplaced as well
                if let Some(issue) = memo.issues.get(&p).cloned() {
                    memo.issues.insert(id, issue);
                }
                tf
            }
            // a long chain: from its top down, not by recursion
            Some(p) => {
                self.read_ancestors(p, memo);
                if let Some(issue) = memo.issues.get(&p).cloned() {
                    memo.issues.insert(id, issue);
                }
                memo.tf.get(&p).copied().unwrap_or(Transform::IDENTITY)
            }
            None => Transform::IDENTITY,
        };
        let own = if ty == "IFCGRIDPLACEMENT" { self.grid_placement(&a)? } else { self.placement(a.at(local))? };
        Ok(parent.mul(&own))
    }

    /// The object placement that `id` is relative to.
    fn parent_placement(&self, id: u64) -> Option<u64> {
        let (ty, a) = self.type_and_args(id).ok()?;
        if ty != "IFCGRIDPLACEMENT" {
            return a.opt_reference(0);
        }
        // IFC4X3 says what it is relative to; before, that is the grid of its axes
        a.opt_reference(0).filter(|_| a.len() > 2).or_else(|| {
            let (_, at) = self.type_and_args(a.opt_reference(a.len().checked_sub(2)?)?).ok()?;
            self.placements.grids.get(at.at(0).as_refs().first()?).copied()
        })
    }

    /// IfcGridPlacement (its attributes `a`), in the coordinates of the grid:
    /// at the crossing of two axes, turned as the first axis, a direction or
    /// a second crossing says.
    fn grid_placement(&self, a: &[Value]) -> Result<Transform> {
        // PlacementLocation and PlacementRefDirection are the last two
        let n = a.len().max(2);
        let Some(at) = a.opt_reference(n - 2) else { bail!("IFCGRIDPLACEMENT without a location") };
        let (o, along) = self.grid_crossing(at)?;
        let x = match a.opt_reference(n - 1) {
            Some(r) if self.model.type_of(r) == Some("IFCVIRTUALGRIDINTERSECTION") => self.grid_crossing(r)?.0 - o,
            Some(_) => self.direction(a.at(n - 1)).unwrap_or(along),
            None => along,
        };
        Ok(frame(o, None, Some(v3(x.x, x.y, 0.0))))
    }

    /// IfcVirtualGridIntersection: the point, and the direction of its first axis there.
    fn grid_crossing(&self, id: u64) -> Result<(V3, V3)> {
        let (_, a) = self.type_and_args(id)?;
        let offsets = a.at(1).as_f64s().unwrap_or_default();
        let offset = |i: usize| offsets.get(i).copied().unwrap_or(0.0);
        let mut axes = Vec::with_capacity(2);
        for (i, axis) in a.at(0).as_refs().into_iter().take(2).enumerate() {
            let (_, ax) = self.type_and_args(axis)?;
            let curve = ax.reference(1)?;
            let pts = if self.model.type_of(curve) == Some("IFCLINE") {
                let (_, l) = self.type_and_args(curve)?;
                let (_, v) = self.type_and_args(l.reference(1)?)?;
                let o = self.point(l.at(0))?;
                vec![o, o + self.direction(v.at(0)).unwrap_or(V3::X) * v.opt_number(1).unwrap_or(1.0)]
            } else {
                // fine enough that a crossing on an arc is exact for any building
                let mut pts = self.curve(curve, &mut ItemContext::new(Sampling::fixed(4096)))?;
                if matches!(self.model.type_of(curve), Some("IFCCIRCLE" | "IFCELLIPSE")) {
                    pts.extend(pts.first().copied());
                }
                pts
            };
            let mut line: Vec<P2> = pts.iter().map(|p| [p.x, p.y]).collect();
            if ax.at(2).as_bool() == Some(false) {
                line.reverse();
            }
            axes.push(offset_polyline(&line, offset(i)));
        }
        let [first, second] = &axes[..] else { bail!("grid intersection #{id} needs two axes") };
        match meet(first, second) {
            Some((p, d)) => Ok((v3(p[0], p[1], offset(2)), v3(d[0], d[1], 0.0))),
            None => bail!("the axes of grid intersection #{id} do not meet"),
        }
    }

    /// Put object placement `id` and those above it in `memo`, the topmost first.
    fn read_ancestors(&self, id: u64, memo: &mut Placements) {
        let mut chain = vec![id];
        let mut seen = FxSet::from_iter([id]);
        let mut last = id;
        while let Some(parent) = self.parent_placement(last) {
            if memo.tf.contains_key(&parent) {
                break;
            }
            if !seen.insert(parent) {
                memo.issues.insert(last, format!("placement #{last}: relative to itself, parent #{parent} ignored"));
                memo.tf.insert(last, Transform::IDENTITY);
                break;
            }
            chain.push(parent);
            last = parent;
        }
        for placement in chain.into_iter().rev() {
            self.object_placement(placement, 0, memo);
        }
    }

    pub(super) fn read_placements(&mut self) {
        if self.model.by_type("IFCGRIDPLACEMENT").next().is_some() {
            for a in self.model.by_type("IFCGRID").filter_map(|g| g.args().ok()) {
                if let Some(p) = a.opt_reference(5) {
                    let axes = (7..10).flat_map(|i| a.at(i).as_refs());
                    self.placements.grids.extend(axes.map(|axis| (axis, p)));
                }
            }
        }
        let ids: Vec<u64> = ["IFCLOCALPLACEMENT", "IFCLINEARPLACEMENT", "IFCGRIDPLACEMENT"].iter().flat_map(|ty| self.model.by_type(ty).map(|e| e.id())).collect();
        // in parallel, each piece with its own memo (shared parents are read once per piece)
        let pieces: Vec<Placements> = ids
            .par_chunks(PREP_CHUNK)
            .map(|c| {
                let mut memo = Placements::default();
                for &id in c {
                    self.object_placement(id, 0, &mut memo);
                }
                memo
            })
            .collect();
        let mut all = Placements::default();
        all.tf.reserve(ids.len());
        for p in pieces {
            all.tf.extend(p.tf);
            all.issues.extend(p.issues);
        }
        self.placements = all;
    }

    /// World transform of an `IfcObjectPlacement`.
    pub fn object_transform(&self, id: u64) -> Transform {
        self.placements.tf.get(&id).copied().unwrap_or(Transform::IDENTITY)
    }

    /// Why object placement `id` (or one it is relative to) fell back to identity.
    pub(super) fn placement_issue(&self, id: Option<u64>) -> Option<&String> {
        self.placements.issues.get(&id?)
    }
}
