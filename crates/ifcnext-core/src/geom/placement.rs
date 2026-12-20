//! Points, directions and placements, and the world transform of every object
//! placement.

use super::{v3_from, ArgsExt, Kernel};
use crate::math::{frame, v3, Transform, V3};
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
}

/// Entities per parallel piece of the kernel's preparation.
const PREP_CHUNK: usize = 4096;

impl Kernel<'_> {
    pub(crate) fn point(&self, v: &Value) -> Result<V3> {
        let id = match v.as_ref() {
            Some(id) => id,
            None => bail!("expected point reference"),
        };
        let (_, a) = self.type_and_args(id)?;
        Ok(v3_from(a.at(0)))
    }

    pub(crate) fn direction(&self, v: &Value) -> Option<V3> {
        let (_, a) = self.type_and_args(v.as_ref()?).ok()?;
        v3_from(a.at(0)).normalized()
    }

    /// IfcAxis2Placement2D/3D, IfcAxis1Placement (or `$` → identity).
    pub(crate) fn placement(&self, v: &Value) -> Result<Transform> {
        let Some(id) = v.as_ref() else { return Ok(Transform::IDENTITY) };
        let (ty, a) = self.type_and_args(id)?;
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
            "IFCLINEARPLACEMENT" => 2, // IFC4X3: the derived CartesianPosition is stored explicitly
            _ => bail!("{ty} is not supported"),
        };
        let parent = match a.opt_reference(0) {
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
        Ok(parent.mul(&self.placement(a.at(local))?))
    }

    /// Put object placement `id` and those above it in `memo`, the topmost first.
    fn read_ancestors(&self, id: u64, memo: &mut Placements) {
        let mut chain = vec![id];
        let mut seen = FxSet::from_iter([id]);
        let mut last = id;
        while let Some(parent) = self.type_and_args(last).ok().and_then(|(_, a)| a.opt_reference(0)) {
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
