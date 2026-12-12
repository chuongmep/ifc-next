//! Indexed triangle mesh with the clean-up operations the kernel relies on.

use crate::math::{Tf, V3};
use crate::FxMap;

/// Indexed triangle mesh.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    /// Vertex positions.
    pub pos: Vec<V3>,
    /// Triangles as three 0-based indices into `pos`.
    pub tri: Vec<[u32; 3]>,
}

impl Mesh {
    /// Whether the mesh has no triangles.
    pub fn is_empty(&self) -> bool {
        self.tri.is_empty()
    }
    /// Push a vertex and return its index.
    #[inline]
    pub fn vertex(&mut self, p: V3) -> u32 {
        self.pos.push(p);
        self.pos.len() as u32 - 1
    }
    /// Append another mesh's vertices and triangles.
    pub fn append(&mut self, o: &Mesh) {
        let base = self.pos.len() as u32;
        self.pos.extend_from_slice(&o.pos);
        self.tri.extend(o.tri.iter().map(|t| [t[0] + base, t[1] + base, t[2] + base]));
    }
    /// Reverse the winding of every triangle.
    pub fn flip(&mut self) {
        self.tri.iter_mut().for_each(|t| t.swap(1, 2));
    }
    /// Transform in place; mirroring transforms keep faces outward.
    pub fn transform(&mut self, tf: &Tf) {
        if tf.is_identity() {
            return;
        }
        self.pos.iter_mut().for_each(|p| *p = tf.point(*p));
        if tf.det() < 0.0 {
            self.flip();
        }
    }
    /// Consuming version of [`Mesh::transform`].
    pub fn transformed(mut self, tf: &Tf) -> Mesh {
        self.transform(tf);
        self
    }
    /// Bounding box `(min, max)` of the vertices used by triangles, or `None` when there are none.
    pub fn bbox(&self) -> Option<(V3, V3)> {
        let mut it = self.tri.iter().flatten().map(|&i| self.pos[i as usize]);
        let f = it.next()?;
        Some(it.fold((f, f), |(a, b), p| (a.min(p), b.max(p))))
    }
    /// Signed volume (positive for closed, outward-oriented meshes).
    pub fn volume(&self) -> f64 {
        self.tri
            .iter()
            .map(|t| {
                let (a, b, c) = (self.pos[t[0] as usize], self.pos[t[1] as usize], self.pos[t[2] as usize]);
                a.dot(b.cross(c))
            })
            .sum::<f64>()
            / 6.0
    }
    /// Total surface area.
    pub fn area(&self) -> f64 {
        self.tri.iter().map(|t| self.tri_normal(t).len() * 0.5).sum()
    }
    /// Unnormalised normal of a triangle (its length is twice the triangle's area).
    #[inline]
    pub fn tri_normal(&self, t: &[u32; 3]) -> V3 {
        let (a, b, c) = (self.pos[t[0] as usize], self.pos[t[1] as usize], self.pos[t[2] as usize]);
        (b - a).cross(c - a)
    }
    /// Merge vertices closer than `eps` (grid snapping), drop degenerate and
    /// unused vertices / triangles. Keeps output compact for exporters.
    pub fn weld(&mut self, eps: f64) {
        let inv = 1.0 / eps.max(1e-12);
        let mut map: FxMap<(i64, i64, i64), u32> = FxMap::default();
        let mut pos = Vec::with_capacity(self.pos.len());
        let mut remap = vec![u32::MAX; self.pos.len()];
        let mut used = vec![false; self.pos.len()];
        self.tri.iter().flatten().for_each(|&i| used[i as usize] = true);
        for (i, p) in self.pos.iter().enumerate() {
            if !used[i] || !p.is_finite() {
                continue;
            }
            let k = ((p.x * inv).round() as i64, (p.y * inv).round() as i64, (p.z * inv).round() as i64);
            remap[i] = *map.entry(k).or_insert_with(|| {
                pos.push(*p);
                pos.len() as u32 - 1
            });
        }
        self.pos = pos;
        let pos = &self.pos;
        let area_eps = eps * eps * 1e-6;
        self.tri = std::mem::take(&mut self.tri)
            .into_iter()
            .filter_map(|t| {
                let r = [remap[t[0] as usize], remap[t[1] as usize], remap[t[2] as usize]];
                if r.contains(&u32::MAX) || r[0] == r[1] || r[1] == r[2] || r[0] == r[2] {
                    return None;
                }
                let (a, b, c) = (pos[r[0] as usize], pos[r[1] as usize], pos[r[2] as usize]);
                ((b - a).cross(c - a).len() > area_eps).then_some(r)
            })
            .collect();
        // compact away vertices only referenced by dropped triangles
        let mut keep = vec![u32::MAX; self.pos.len()];
        let mut pos = Vec::with_capacity(self.pos.len());
        for t in self.tri.iter_mut() {
            for i in t.iter_mut() {
                if keep[*i as usize] == u32::MAX {
                    keep[*i as usize] = pos.len() as u32;
                    pos.push(self.pos[*i as usize]);
                }
                *i = keep[*i as usize];
            }
        }
        self.pos = pos;
    }
    /// Split triangles whose edges pass through other vertices (T-junctions,
    /// typically left by booleans) so that the mesh becomes watertight.
    /// Call after [`Mesh::weld`].
    /// One pass is enough: every original vertex is inserted at once, and the
    /// centroids it adds are never used as split points (that would cascade
    /// through sliver triangles).
    pub fn fix_t_junctions(&mut self, eps: f64) -> bool {
        let n = self.pos.len();
        if n < 4 {
            return false;
        }
        let key = |p: V3, ax: usize| [p.x, p.y, p.z][ax];
        let orders: Vec<Vec<u32>> = (0..3)
            .map(|ax| {
                let mut o: Vec<u32> = (0..n as u32).collect();
                o.sort_by(|&a, &b| key(self.pos[a as usize], ax).total_cmp(&key(self.pos[b as usize], ax)));
                o
            })
            .collect();
        let mut out = Mesh { pos: self.pos.clone(), tri: Vec::with_capacity(self.tri.len()) };
        let mut on_edge: Vec<(f64, u32)> = Vec::new();
        let mut changed = false;
        for t in &self.tri {
            // A needle triangle (one vertex on the opposite side) contributes
            // nothing once its sides are split, but its own vertex can never
            // split its longest side, which would leave that side unmatched.
            let p = [self.pos[t[0] as usize], self.pos[t[1] as usize], self.pos[t[2] as usize]];
            let l = (0..3).max_by(|&i, &j| (p[(i + 1) % 3] - p[i]).len().total_cmp(&(p[(j + 1) % 3] - p[j]).len())).unwrap();
            let (pa, d) = (p[l], p[(l + 1) % 3] - p[l]);
            if d.cross(p[(l + 2) % 3] - pa).len() <= eps * d.len() {
                changed = true;
                continue;
            }
            let mut ring: Vec<u32> = Vec::with_capacity(3);
            let mut split = false;
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                let (pa, pb) = (self.pos[a as usize], self.pos[b as usize]);
                ring.push(a);
                let d = pb - pa;
                let len2 = d.dot(d);
                if len2 <= eps * eps {
                    continue;
                }
                // scan the axis along which this edge is shortest
                let ext = [(pa.x - pb.x).abs(), (pa.y - pb.y).abs(), (pa.z - pb.z).abs()];
                let ax = (0..3).min_by(|&i, &j| ext[i].total_cmp(&ext[j])).unwrap();
                let (lo, hi) = (key(pa, ax).min(key(pb, ax)) - eps, key(pa, ax).max(key(pb, ax)) + eps);
                let ord = &orders[ax];
                let start = ord.partition_point(|&i| key(self.pos[i as usize], ax) < lo);
                on_edge.clear();
                for &v in ord[start..].iter().take_while(|&&i| key(self.pos[i as usize], ax) <= hi) {
                    if t.contains(&v) {
                        continue;
                    }
                    let p = self.pos[v as usize];
                    let s = (p - pa).dot(d) / len2;
                    if s <= 1e-9 || s >= 1.0 - 1e-9 {
                        continue;
                    }
                    if (pa + d * s - p).len() <= eps {
                        on_edge.push((s, v));
                    }
                }
                if !on_edge.is_empty() {
                    split = true;
                    on_edge.sort_by(|x, y| x.0.total_cmp(&y.0));
                    ring.extend(on_edge.iter().map(|x| x.1));
                }
            }
            if !split {
                out.tri.push(*t);
                continue;
            }
            changed = true;
            // Fan from the centroid: every ring edge lies on a side of the
            // original triangle, so each fan triangle is valid regardless of
            // how nearly collinear the inserted points are.
            let (a, b, c) = (self.pos[t[0] as usize], self.pos[t[1] as usize], self.pos[t[2] as usize]);
            let ci = out.vertex((a + b + c) * (1.0 / 3.0));
            for i in 0..ring.len() {
                out.tri.push([ring[i], ring[(i + 1) % ring.len()], ci]);
            }
        }
        *self = out;
        changed
    }

    /// True if every edge is shared by exactly two oppositely oriented
    /// triangles (call after [`Mesh::weld`]).
    pub fn is_closed(&self) -> bool {
        if self.tri.is_empty() {
            return false;
        }
        let mut edges: FxMap<(u32, u32), i32> = FxMap::default();
        for t in &self.tri {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                *edges.entry((a.min(b), a.max(b))).or_insert(0) += if a < b { 1 } else { -1 };
            }
        }
        edges.values().all(|&v| v == 0)
    }
    /// Flip triangles so that every edge shared by exactly two triangles is
    /// traversed in opposite directions (call after [`Mesh::weld`]). Each
    /// connected patch keeps the orientation of the majority of its
    /// triangles. Returns true if anything was flipped.
    pub fn orient_consistently(&mut self) -> bool {
        let nt = self.tri.len();
        let mut by_edge: FxMap<(u32, u32), Vec<usize>> = FxMap::default();
        for (i, t) in self.tri.iter().enumerate() {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                by_edge.entry((a.min(b), a.max(b))).or_default().push(i);
            }
        }
        // does triangle `t` run along a→b?
        let forward = |t: &[u32; 3], a: u32, b: u32| (0..3).any(|k| t[k] == a && t[(k + 1) % 3] == b);
        let mut flip = vec![false; nt];
        let mut seen = vec![false; nt];
        let mut changed = false;
        for start in 0..nt {
            if seen[start] {
                continue;
            }
            // flood fill one patch, deciding flips relative to `start`
            let mut patch = vec![start];
            seen[start] = true;
            let mut i = 0;
            while i < patch.len() {
                let ti = patch[i];
                i += 1;
                let t = self.tri[ti];
                for k in 0..3 {
                    let (a, b) = (t[k], t[(k + 1) % 3]);
                    let Some(adj) = by_edge.get(&(a.min(b), a.max(b))) else { continue };
                    if adj.len() != 2 {
                        continue; // boundary or non-manifold edge
                    }
                    let tj = if adj[0] == ti { adj[1] } else { adj[0] };
                    if seen[tj] {
                        continue;
                    }
                    seen[tj] = true;
                    // consistent iff the neighbour runs b→a (after our own flip)
                    let same = forward(&self.tri[tj], a, b);
                    flip[tj] = flip[ti] ^ same;
                    patch.push(tj);
                }
            }
            let flipped = patch.iter().filter(|&&t| flip[t]).count();
            let invert = flipped * 2 > patch.len();
            for &t in &patch {
                if flip[t] != invert {
                    self.tri[t].swap(1, 2);
                    changed = true;
                }
            }
        }
        changed
    }
    /// Make a closed solid outward-facing (flip if its signed volume is negative).
    pub fn orient_outward(&mut self) {
        if self.volume() < 0.0 {
            self.flip();
        }
    }
    /// Axis aligned box `[a,b]` (outward faces).
    pub fn cuboid(a: V3, b: V3) -> Mesh {
        let mut m = Mesh::default();
        for i in 0..8 {
            m.vertex(crate::math::v3(
                if i & 1 == 0 { a.x } else { b.x },
                if i & 2 == 0 { a.y } else { b.y },
                if i & 4 == 0 { a.z } else { b.z },
            ));
        }
        m.tri = vec![
            [0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], // -z, +z
            [0, 1, 4], [1, 5, 4], [2, 6, 3], [3, 6, 7], // -y, +y
            [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5], // -x, +x
        ];
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::v3;

    #[test]
    fn cuboid_properties() {
        let m = Mesh::cuboid(V3::ZERO, v3(2., 3., 4.));
        assert!((m.volume() - 24.0).abs() < 1e-12);
        assert!((m.area() - 52.0).abs() < 1e-12);
        assert!(m.is_closed());
        assert_eq!(m.bbox(), Some((V3::ZERO, v3(2., 3., 4.))));
    }

    #[test]
    fn mirror_keeps_orientation() {
        let mut m = Mesh::cuboid(V3::ZERO, v3(1., 1., 1.));
        let mirror = Tf { x: -V3::X, ..Tf::IDENTITY };
        m.transform(&mirror);
        assert!(m.volume() > 0.0);
    }

    #[test]
    fn weld_merges_and_drops_degenerates() {
        let mut a = Mesh::cuboid(V3::ZERO, v3(1., 1., 1.));
        // split into a triangle soup
        let mut soup = Mesh::default();
        for t in &a.tri {
            let i = [soup.vertex(a.pos[t[0] as usize]), soup.vertex(a.pos[t[1] as usize]), soup.vertex(a.pos[t[2] as usize])];
            soup.tri.push(i);
        }
        let d = soup.vertex(v3(5., 5., 5.));
        soup.tri.push([d, d, 0]);
        assert!(!soup.is_closed());
        soup.weld(1e-6);
        assert_eq!(soup.pos.len(), 8);
        assert_eq!(soup.tri.len(), 12);
        assert!(soup.is_closed());
        a.flip();
        a.orient_outward();
        assert!(a.volume() > 0.0);
    }

    #[test]
    fn t_junction_with_needle_triangle() {
        // a boolean fragment left a zero-area needle along a cube edge: its
        // long side can't be split by its own middle vertex, so it must go
        let mut m = Mesh::cuboid(V3::ZERO, v3(1., 1., 1.));
        let t = m.tri[0];
        let (a, b) = (t[0], t[1]);
        let mid = m.vertex((m.pos[a as usize] + m.pos[b as usize]) * 0.5);
        m.tri.push([a, mid, b]);
        assert!(!m.is_closed());
        assert!(m.fix_t_junctions(1e-9));
        assert!(m.is_closed());
        assert!((m.volume() - 1.0).abs() < 1e-12);
    }
}
