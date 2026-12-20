//! Points added to a triangulated region of the plane, its edge kept as it is.

use crate::tess::{delaunay_flip, P2};
use crate::FxMap;

const NONE: u32 = u32::MAX;

/// A triangulation to which points can be added, kept (nearly) Delaunay.
pub(super) struct Triangulation {
    pub pts: Vec<P2>,
    /// Counter-clockwise.
    pub tris: Vec<[u32; 3]>,
    /// The triangle across each side (`k`: from corner `k` to the next), or [`NONE`].
    mates: Vec<[u32; 3]>,
    /// Where the last point went: the next one is usually near.
    last: usize,
}

fn cross(a: P2, b: P2, c: P2) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// Whether `d` is inside the circle through `a`, `b`, `c` (beyond rounding).
fn in_circle(a: P2, b: P2, c: P2, d: P2) -> bool {
    let [a, b, c] = [a, b, c].map(|p| [p[0] - d[0], p[1] - d[1]]);
    let sq = |p: P2| p[0] * p[0] + p[1] * p[1];
    let (sa, sb, sc) = (sq(a), sq(b), sq(c));
    let det = sa * (b[0] * c[1] - c[0] * b[1]) - sb * (a[0] * c[1] - c[0] * a[1]) + sc * (a[0] * b[1] - b[0] * a[1]);
    det > 1e-9 * sa.max(sb).max(sc).powi(2)
}

impl Triangulation {
    pub fn new(pts: Vec<P2>, mut tris: Vec<[u32; 3]>) -> Triangulation {
        delaunay_flip(&pts, &mut tris);
        let mut sides: FxMap<(u32, u32), (u32, usize)> = FxMap::default();
        for (i, t) in tris.iter().enumerate() {
            (0..3).for_each(|k| {
                sides.insert((t[k], t[(k + 1) % 3]), (i as u32, k));
            });
        }
        let mates = tris.iter().map(|t| [0, 1, 2].map(|k| sides.get(&(t[(k + 1) % 3], t[k])).map_or(NONE, |s| s.0))).collect();
        Triangulation { pts, tris, mates, last: 0 }
    }

    fn at(&self, i: u32) -> P2 {
        self.pts[i as usize]
    }

    /// The triangle that holds `p`.
    fn find(&self, p: P2) -> Option<usize> {
        let low = |i: usize| {
            let t = self.tris[i];
            (0..3).map(|k| (k, cross(self.at(t[k]), self.at(t[(k + 1) % 3]), p))).min_by(|a, b| a.1.total_cmp(&b.1)).expect("three sides")
        };
        // towards it from triangle to triangle, until a notch of the region is in the way
        let mut i = self.last;
        for _ in 0..self.tris.len() {
            let (k, c) = low(i);
            if c >= 0.0 {
                return Some(i);
            }
            match self.mates[i][k] {
                NONE => break,
                m => i = m as usize,
            }
        }
        (0..self.tris.len()).find(|&i| low(i).1 >= 0.0)
    }

    fn replace_mate(&mut self, tri: u32, from: u32, to: u32) {
        if tri != NONE {
            self.mates[tri as usize].iter_mut().filter(|m| **m == from).for_each(|m| *m = to);
        }
    }

    /// Turn the side between triangle `i` (its side 0, the new point its
    /// corner 2) and the one across it, if `when` says so.
    fn flip(&mut self, i: usize, when: impl Fn(&Self, [u32; 4]) -> bool) -> Option<usize> {
        let m = self.mates[i][0];
        if m == NONE {
            return None;
        }
        let [a, b, q] = self.tris[i];
        let (j, t) = (m as usize, self.tris[m as usize]);
        let k = (0..3).find(|&k| t[k] == b && t[(k + 1) % 3] == a)?;
        let d = t[(k + 2) % 3];
        let (pa, pb, pd, pq) = (self.at(a), self.at(b), self.at(d), self.at(q));
        if d == q || cross(pa, pd, pq) <= 0.0 || cross(pd, pb, pq) <= 0.0 || !when(self, [a, b, q, d]) {
            return None;
        }
        let (ad, db) = (self.mates[j][(k + 1) % 3], self.mates[j][(k + 2) % 3]);
        let (bq, qa) = (self.mates[i][1], self.mates[i][2]);
        self.tris[i] = [a, d, q];
        self.mates[i] = [ad, m, qa];
        self.tris[j] = [d, b, q];
        self.mates[j] = [db, bq, i as u32];
        self.replace_mate(ad, m, i as u32);
        self.replace_mate(bq, i as u32, m);
        Some(j)
    }

    /// Add `p`; false when it is outside the region or on its edge.
    pub fn insert(&mut self, p: P2) -> bool {
        let Some(i) = self.find(p) else { return false };
        self.last = i;
        let t = self.tris[i];
        let size = (0..3).map(|k| (self.at(t[k])[0] - p[0]).abs() + (self.at(t[k])[1] - p[1]).abs()).fold(0.0, f64::max);
        let sides = [0, 1, 2].map(|k| cross(self.at(t[k]), self.at(t[(k + 1) % 3]), p));
        let flat = (0..3).filter(|&k| sides[k] <= 1e-9 * size * size).collect::<Vec<_>>();
        if flat.len() > 1 || flat.iter().any(|&k| self.mates[i][k] == NONE) {
            return false; // a corner, or a side of the region
        }
        let q = self.pts.len() as u32;
        self.pts.push(p);
        let n = self.mates[i];
        let (j, k) = (self.tris.len() as u32, self.tris.len() as u32 + 1);
        self.tris[i] = [t[0], t[1], q];
        self.tris.extend([[t[1], t[2], q], [t[2], t[0], q]]);
        self.mates[i] = [n[0], j, k];
        self.mates.extend([[n[1], k, i as u32], [n[2], i as u32, j]]);
        self.replace_mate(n[1], i as u32, j);
        self.replace_mate(n[2], i as u32, k);
        let mut todo = vec![i, j as usize, k as usize];
        if let Some(&f) = flat.first() {
            // on a side: the triangle without an area goes
            let f = todo[f];
            todo.extend(self.flip(f, |_, _| true));
        }
        while let Some(i) = todo.pop() {
            if let Some(j) = self.flip(i, |s, [a, b, q, d]| in_circle(s.at(a), s.at(b), s.at(q), s.at(d))) {
                todo.extend([i, j]);
            }
        }
        true
    }

    /// The sides inside the region, as pairs of points.
    pub fn inner_sides(&self) -> Vec<(u32, u32)> {
        let sides = self.tris.iter().zip(&self.mates).enumerate();
        sides.flat_map(|(i, (t, n))| (0..3).filter(move |&k| n[k] != NONE && (i as u32) < n[k]).map(move |k| (t[k], t[(k + 1) % 3]))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tess::{twice_signed_area, triangulate};

    #[test]
    fn points_go_in_and_the_area_stays() {
        // an L: the way between two of its points may lead outside
        let ring = [[0., 0.], [6., 0.], [6., 2.], [2., 2.], [2., 6.], [0., 6.]];
        let mut t = Triangulation::new(ring.to_vec(), triangulate(&ring, &[]));
        let mut added = 0;
        for i in 0..=12 {
            for j in 0..=12 {
                added += t.insert([i as f64 * 0.5, j as f64 * 0.5]) as usize;
            }
        }
        // the inside points of the L on a grid of 0.5: not those on its edge
        assert_eq!(added, 11 * 3 + 3 * 8);
        let area: f64 = t.tris.iter().map(|t2| cross(t.at(t2[0]), t.at(t2[1]), t.at(t2[2]))).sum();
        assert!((area - twice_signed_area(&ring)).abs() < 1e-9);
        assert!(t.tris.iter().all(|x| cross(t.at(x[0]), t.at(x[1]), t.at(x[2])) > 1e-9));
        // two triangles per inside point, and one per corner or side point of the edge but two
        assert_eq!(t.tris.len(), 2 * added + 4);
        for (i, n) in t.mates.iter().enumerate() {
            for (k, &mate) in n.iter().enumerate() {
                if mate != NONE {
                    let (a, b) = (t.tris[i][k], t.tris[i][(k + 1) % 3]);
                    let o = t.tris[mate as usize];
                    assert!((0..3).any(|l| o[l] == b && o[(l + 1) % 3] == a));
                }
            }
        }
    }
}
