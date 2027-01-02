//! Indexed triangle mesh with the clean-up operations the kernel relies on.

use crate::math::{Transform, V3};
use std::cell::RefCell;

/// `x.round() as i64` (halves away from zero, saturating), without the
/// library call `round` is on x86-64.
#[inline]
fn round_i64(x: f64) -> i64 {
    let t = x as i64;
    let rest = x - t as f64;
    t.saturating_add((rest >= 0.5) as i64 - (rest <= -0.5) as i64)
}

/// The cell of the weld grid `p` falls in (`inv`: cells per unit).
#[inline]
fn cell(p: V3, inv: f64) -> [i64; 3] {
    [round_i64(p.x * inv), round_i64(p.y * inv), round_i64(p.z * inv)]
}

/// Not a vertex.
const NONE: u32 = u32::MAX;

/// Buffers [`Mesh::weld`] needs for every mesh, kept per thread.
#[derive(Default)]
struct WeldBuffers {
    /// Open addressing table of grid cells: hash (high half) and first vertex of the cell.
    table: Vec<u64>,
    /// For each vertex the first one in its cell; [`NONE`] if unused or not finite.
    first: Vec<u32>,
    /// For each first vertex its index in the result.
    index: Vec<u32>,
}

/// Most entries of a buffer a thread keeps for the next mesh.
const KEEP_MAX: usize = 1 << 18;

thread_local! {
    static WELD: RefCell<WeldBuffers> = RefCell::default();
}

/// The edges of a mesh, grouped by the lower of their two vertices, each with
/// how often triangles run along it upwards minus downwards: 0 when the edge
/// is sewn. Built once for all that asks for the mesh's open edges.
struct Edges {
    /// The group of vertex `v` is `list[start[v]..start[v] + len[v]]`.
    start: Vec<u32>,
    len: Vec<u32>,
    list: Vec<(u32, i32)>,
}

impl Edges {
    /// Groups longer than this are sorted: a vertex can have any number of edges.
    const SORTED: usize = 16;

    /// Edges of the triangles `tri` over `n` vertices; `None` when an index is out of range.
    fn new<'a>(n: usize, tri: impl Iterator<Item = &'a [u32; 3]> + Clone) -> Option<Edges> {
        let edges = |t: &[u32; 3]| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])];
        let mut start = vec![0u32; n + 1];
        for t in tri.clone() {
            if t.iter().any(|&i| i as usize >= n) {
                return None;
            }
            for (a, b) in edges(t) {
                start[a.min(b) as usize] += 1;
            }
        }
        let mut total = 0;
        for s in start.iter_mut() {
            total += *s;
            *s = total;
        }
        // filled from the end of each group: `start` then holds where it begins
        let mut list = vec![(0, 0); total as usize];
        for t in tri {
            for (a, b) in edges(t) {
                let s = &mut start[a.min(b) as usize];
                *s -= 1;
                list[*s as usize] = (a.max(b), if a < b { 1 } else { -1 });
            }
        }
        // one entry per edge
        let mut len = vec![0u32; n];
        for v in 0..n {
            let g = &mut list[start[v] as usize..start[v + 1] as usize];
            let sorted = g.len() > Edges::SORTED;
            if sorted {
                g.sort_unstable_by_key(|e| e.0);
            }
            let mut k = 0usize;
            for i in 0..g.len() {
                let (hi, way) = g[i];
                // sorted: only the last entry can be the same edge
                let seen = if sorted { k.saturating_sub(1) } else { 0 };
                match g[seen..k].iter_mut().find(|e| e.0 == hi) {
                    Some(e) => e.1 += way,
                    None => {
                        g[k] = (hi, way);
                        k += 1;
                    }
                }
            }
            len[v] = k as u32;
        }
        Some(Edges { start, len, list })
    }

    /// The edges `(upper vertex, balance)` whose lower vertex is `v`.
    #[inline]
    fn of(&self, v: usize) -> &[(u32, i32)] {
        let s = self.start[v] as usize;
        &self.list[s..s + self.len[v] as usize]
    }

    fn all_sewn(&self) -> bool {
        (0..self.len.len()).all(|v| self.of(v).iter().all(|e| e.1 == 0))
    }

    /// Whether the edge `a`-`b` is in the mesh and not sewn.
    #[inline]
    fn is_open(&self, a: u32, b: u32) -> bool {
        let (g, hi) = (self.of(a.min(b) as usize), a.max(b));
        if g.len() > Edges::SORTED {
            // longer than that after merging: the group was sorted
            return g.binary_search_by_key(&hi, |e| e.0).is_ok_and(|i| g[i].1 != 0);
        }
        g.iter().any(|e| e.0 == hi && e.1 != 0)
    }
}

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
    pub fn add_vertex(&mut self, p: V3) -> u32 {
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
    pub fn transform(&mut self, tf: &Transform) {
        if tf.is_identity() {
            return;
        }
        self.pos.iter_mut().for_each(|p| *p = tf.point(*p));
        if tf.det() < 0.0 {
            self.flip();
        }
    }
    /// Consuming version of [`Mesh::transform`].
    pub fn transformed(mut self, tf: &Transform) -> Mesh {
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
    ///
    /// The tetrahedra are taken from a corner of the mesh, not from the origin:
    /// far from the origin (map coordinates, hundreds of kilometres) the terms
    /// from the origin are huge and cancel, and the volume lost all its digits.
    pub fn volume(&self) -> f64 {
        let Some(t0) = self.tri.first() else { return 0.0 };
        let o = self.pos[t0[0] as usize];
        self.tri
            .iter()
            .map(|t| {
                let (a, b, c) = (self.pos[t[0] as usize] - o, self.pos[t[1] as usize] - o, self.pos[t[2] as usize] - o);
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
        WELD.with_borrow_mut(|buffers| self.weld_with(eps, buffers));
    }

    fn weld_with(&mut self, eps: f64, WeldBuffers { table, first, index }: &mut WeldBuffers) {
        let inv = 1.0 / eps.max(1e-12);
        let n = self.pos.len();
        // which vertices are used (0), then the first vertex of the cell of each
        first.clear();
        first.resize(n, NONE);
        self.tri.iter().flatten().for_each(|&i| first[i as usize] = 0);
        let slots = (n * 2).next_power_of_two().max(16);
        let mask = slots - 1;
        const FREE: u64 = u64::MAX;
        table.clear();
        table.resize(slots, FREE);
        for (i, p) in self.pos.iter().enumerate() {
            if first[i] == NONE {
                continue;
            }
            if !p.is_finite() {
                first[i] = NONE;
                continue;
            }
            let c = cell(*p, inv);
            let mut h = 0u64;
            for x in c {
                h = (h.rotate_left(5) ^ x as u64).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
            }
            // the high bits are the mixed ones
            h ^= h >> 32;
            let tag = h << 32;
            let mut at = (h >> 7) as usize & mask;
            first[i] = loop {
                let e = table[at];
                if e == FREE {
                    table[at] = tag | i as u64;
                    break i as u32;
                }
                if e & !0xffff_ffff == tag && cell(self.pos[e as u32 as usize], inv) == c {
                    break e as u32;
                }
                at = (at + 1) & mask;
            };
        }
        // keep the sound triangles, and the vertices they use in that order
        let area_eps = eps * eps * 1e-6;
        index.clear();
        index.resize(n, NONE);
        let old = std::mem::take(&mut self.pos);
        let mut pos = Vec::with_capacity(n);
        self.tri.retain_mut(|t| {
            let r = t.map(|i| first[i as usize]);
            if r.contains(&NONE) || r[0] == r[1] || r[1] == r[2] || r[0] == r[2] {
                return false;
            }
            let [a, b, c] = r.map(|i| old[i as usize]);
            // `!(>)`: an area that is not a number is dropped too
            if !matches!((b - a).cross(c - a).len().partial_cmp(&area_eps), Some(std::cmp::Ordering::Greater)) {
                return false;
            }
            *t = r.map(|i| {
                let k = &mut index[i as usize];
                if *k == NONE {
                    *k = pos.len() as u32;
                    pos.push(old[i as usize]);
                }
                *k
            });
            true
        });
        self.pos = pos;
        if n > KEEP_MAX {
            (*table, *first, *index) = Default::default();
        }
    }
    /// Number the vertices in the order the triangles use them, as
    /// [`Mesh::weld`] leaves them (every vertex must be used).
    pub(crate) fn renumber(&mut self) {
        let mut index = vec![NONE; self.pos.len()];
        let mut pos = Vec::with_capacity(self.pos.len());
        for i in self.tri.iter_mut().flatten() {
            let k = &mut index[*i as usize];
            if *k == NONE {
                *k = pos.len() as u32;
                pos.push(self.pos[*i as usize]);
            }
            *i = *k;
        }
        self.pos = pos;
    }
    /// Split triangles whose edges pass through other vertices (T-junctions,
    /// typically left by booleans) so that the mesh becomes watertight.
    /// Call after [`Mesh::weld`].
    /// One pass is enough: every original vertex is inserted at once, and the
    /// centroids it adds are never used as split points (that would cascade
    /// through sliver triangles).
    ///
    /// Only open edges are looked at (an edge that two triangles run along in
    /// opposite directions is sewn already), and only the ends of open edges
    /// split them: a vertex inside a sewn patch cannot close a gap. The work
    /// is that of the mesh's borders, not of its whole surface.
    pub fn fix_t_junctions(&mut self, eps: f64) -> bool {
        self.split_open_edges(eps, None)
    }

    /// [`Mesh::is_closed`], and [`Mesh::fix_t_junctions`] if it is not: the
    /// mesh's edges are looked up once for both.
    pub(crate) fn sew(&mut self, eps: f64) {
        match Edges::new(self.pos.len(), self.tri.iter()) {
            Some(e) if e.all_sewn() => {}
            e => {
                self.split_open_edges(eps, e);
            }
        }
    }

    /// [`Mesh::fix_t_junctions`] with the mesh's edges `edges`, if they are known.
    #[expect(clippy::too_many_lines, reason = "the steps share their buffers; a hot path")]
    fn split_open_edges(&mut self, eps: f64, edges: Option<Edges>) -> bool {
        let n = self.pos.len();
        if n < 4 {
            return false;
        }
        let key = |p: V3, ax: usize| [p.x, p.y, p.z][ax];
        // A needle triangle (one vertex on the opposite side) contributes
        // nothing once its sides are split, but its own vertex can never
        // split its longest side, which would leave that side unmatched:
        // needles are dropped, and their edges do not count as sewn.
        let needle = |t: &[u32; 3]| {
            let p = [self.pos[t[0] as usize], self.pos[t[1] as usize], self.pos[t[2] as usize]];
            // nearly every triangle is far from being one: told without a root
            let (u, v, w) = (p[1] - p[0], p[2] - p[1], p[0] - p[2]);
            let (area, side) = (u.cross(w), u.dot(u).max(v.dot(v)).max(w.dot(w)));
            if area.dot(area) > 4.0 * eps * eps * side {
                return false;
            }
            let l = (0..3).max_by(|&i, &j| (p[(i + 1) % 3] - p[i]).len().total_cmp(&(p[(j + 1) % 3] - p[j]).len())).unwrap();
            let (pa, d) = (p[l], p[(l + 1) % 3] - p[l]);
            d.cross(p[(l + 2) % 3] - pa).len() <= eps * d.len()
        };
        let needles: Vec<bool> = self.tri.iter().map(needle).collect();
        let edges = match edges {
            Some(e) if !needles.contains(&true) => e,
            _ => Edges::new(n, self.tri.iter().zip(&needles).filter(|x| !x.1).map(|x| x.0)).expect("triangles index the mesh's vertices"),
        };
        let mut border = vec![false; n];
        for a in 0..n {
            for (b, _) in edges.of(a).iter().filter(|e| e.1 != 0) {
                border[a] = true;
                border[*b as usize] = true;
            }
        }
        // the border vertices sorted along each axis, with their coordinate
        let orders: Vec<Vec<(f64, u32)>> = (0..3)
            .map(|ax| {
                let mut o: Vec<(f64, u32)> = (0..n as u32).filter(|&i| border[i as usize]).map(|i| (key(self.pos[i as usize], ax), i)).collect();
                o.sort_by(|a, b| a.0.total_cmp(&b.0));
                o
            })
            .collect();
        let mut out = Mesh { pos: self.pos.clone(), tri: Vec::with_capacity(self.tri.len()) };
        let mut on_edge: Vec<(f64, u32)> = Vec::new();
        let mut ring: Vec<u32> = Vec::new();
        let mut changed = false;
        for (t, &is_needle) in self.tri.iter().zip(&needles) {
            if is_needle {
                changed = true;
                continue;
            }
            ring.clear();
            let mut split = false;
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                ring.push(a);
                // an open edge has both ends on the border
                if !(border[a as usize] && border[b as usize] && edges.is_open(a, b)) {
                    continue;
                }
                let (pa, pb) = (self.pos[a as usize], self.pos[b as usize]);
                let d = pb - pa;
                let len2 = d.dot(d);
                if len2 <= eps * eps {
                    continue;
                }
                // scan the axis whose slab around this edge holds the fewest vertices: the
                // thinnest slab can hold a whole flat face, the longest a whole model
                let slab = |ax: usize| {
                    let (lo, hi) = (key(pa, ax).min(key(pb, ax)) - eps, key(pa, ax).max(key(pb, ax)) + eps);
                    let ord = &orders[ax];
                    let start = ord.partition_point(|x| x.0 < lo);
                    let end = start + ord[start..].partition_point(|x| x.0 <= hi);
                    start..end
                };
                let (ax, range) = (0..3).map(|ax| (ax, slab(ax))).min_by_key(|(_, r)| r.len()).unwrap();
                on_edge.clear();
                for &(_, v) in &orders[ax][range] {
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
            let ci = out.add_vertex((a + b + c) * (1.0 / 3.0));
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
        // every edge takes two sides of triangles: an odd number cannot pair up
        if self.tri.is_empty() || self.tri.len() % 2 == 1 {
            return false;
        }
        Edges::new(self.pos.len(), self.tri.iter()).is_some_and(|e| e.all_sewn())
    }
    /// Remove the triangles thinner than `eps` that no other triangle is sewn
    /// to: they cover nothing, but show as a line, for example across a doorway.
    pub(crate) fn drop_loose_needles(&mut self, eps: f64) {
        let pos = &self.pos;
        let wide = |t: &[u32; 3]| {
            let [a, b, c] = t.map(|i| pos[i as usize]);
            let longest = (b - a).len().max((c - b).len()).max((a - c).len());
            (b - a).cross(c - a).len() > eps * longest
        };
        // most meshes have none, and need no edges
        if self.tri.iter().all(wide) {
            return;
        }
        let Some(edges) = Edges::new(self.pos.len(), self.tri.iter()).filter(|e| !e.all_sewn()) else { return };
        self.tri.retain(|t| {
            let loose = [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])].iter().all(|&(a, b)| edges.is_open(a, b));
            !loose || wide(t)
        });
    }
    /// Remove pairs of triangles on the same three vertices, one the reverse of
    /// the other: a flap without a thickness, which shows as a line. A mesh
    /// that is nothing else is a sheet with two sides, and stays.
    pub(crate) fn drop_flaps(&mut self) {
        // the vertices from the smallest on, and whether the other two are swapped
        let key = |t: &[u32; 3]| {
            let mut t = *t;
            let least = (0..3).min_by_key(|&i| t[i]).unwrap_or(0);
            t.rotate_left(least);
            (t[0], t[1].min(t[2]), t[1].max(t[2]), t[1] > t[2])
        };
        // most meshes have none: sorting shows that faster than counting
        let mut keys: Vec<_> = self.tri.iter().map(key).collect();
        keys.sort_unstable();
        if !keys.windows(2).any(|w| (w[0].0, w[0].1, w[0].2) == (w[1].0, w[1].1, w[1].2) && w[0].3 != w[1].3) {
            return;
        }
        let mut count: crate::FxMap<_, u32> = crate::FxMap::default();
        for t in &self.tri {
            *count.entry(key(t)).or_default() += 1;
        }
        // of each kind, as many go as there are of its reverse
        let mut extra: crate::FxMap<_, u32> = count.iter().filter_map(|(&(a, b, c, r), &n)| count.get(&(a, b, c, !r)).map(|&m| ((a, b, c, r), n.min(m)))).collect();
        if extra.is_empty() || extra.values().sum::<u32>() as usize == self.tri.len() {
            return;
        }
        self.tri.retain(|t| match extra.get_mut(&key(t)) {
            Some(n) if *n > 0 => {
                *n -= 1;
                false
            }
            _ => true,
        });
    }
    /// The parts of a welded mesh that share no vertex, in the order of their first triangle.
    pub(crate) fn pieces(&self) -> Vec<Mesh> {
        // each vertex leads to another of its piece, the first one to itself
        let mut lead: Vec<u32> = (0..self.pos.len() as u32).collect();
        fn first(lead: &mut [u32], mut v: u32) -> u32 {
            while lead[v as usize] != v {
                lead[v as usize] = lead[lead[v as usize] as usize];
                v = lead[v as usize];
            }
            v
        }
        for t in &self.tri {
            let a = first(&mut lead, t[0]);
            for &v in &t[1..] {
                let b = first(&mut lead, v);
                lead[b as usize] = a;
            }
        }
        let mut place = crate::FxMap::default();
        let mut pieces: Vec<Mesh> = Vec::new();
        // where each vertex is in its piece: it belongs to one only
        let mut index = vec![NONE; self.pos.len()];
        for t in &self.tri {
            let at = *place.entry(first(&mut lead, t[0])).or_insert(pieces.len());
            if at == pieces.len() {
                pieces.push(Mesh::default());
            }
            let piece = &mut pieces[at];
            let tri = t.map(|v| {
                let i = &mut index[v as usize];
                if *i == NONE {
                    *i = piece.pos.len() as u32;
                    piece.pos.push(self.pos[v as usize]);
                }
                *i
            });
            piece.tri.push(tri);
        }
        pieces
    }
    /// Whether the mesh is the skin of a solid: closed, or open only along
    /// cracks no wider than `gap`, as a boolean of faces that nearly touch
    /// leaves them. An open surface, such as terrain, is not.
    pub(crate) fn is_solid(&self, gap: f64) -> bool {
        if self.is_closed() {
            return true;
        }
        let Some(edges) = Edges::new(self.pos.len(), self.tri.iter()).filter(|_| !self.tri.is_empty()) else { return false };
        // the open edges, each in the direction of the triangle it belongs to
        let mut open: Vec<(V3, V3)> = Vec::new();
        for a in 0..self.pos.len() {
            for &(b, way) in edges.of(a).iter().filter(|e| e.1 != 0) {
                let (p, q) = (self.pos[a], self.pos[b as usize]);
                open.push(if way > 0 { (p, q - p) } else { (q, p - q) });
            }
        }
        // all along each of them there must be one that runs the other way
        let across = |p: V3, d: V3| {
            open.iter().any(|&(q, e)| {
                let along = ((p - q).dot(e) / e.dot(e).max(f64::MIN_POSITIVE)).clamp(0.0, 1.0);
                (q + e * along - p).len() <= gap && d.dot(e) < 0.0
            })
        };
        open.iter().all(|&(p, d)| d.len() <= gap || [0.1, 0.3, 0.5, 0.7, 0.9].iter().all(|&k| across(p + d * k, d)))
    }
    /// The mesh with only the first of the triangles that have the same three
    /// vertices; `None` when there are no such triangles.
    pub(crate) fn without_repeats(&self) -> Option<Mesh> {
        let mut seen: crate::FxMap<[u32; 3], ()> = crate::FxMap::default();
        let mut tri = self.tri.clone();
        tri.retain(|t| {
            let mut key = *t;
            key.sort_unstable();
            seen.insert(key, ()).is_none()
        });
        (tri.len() < self.tri.len()).then(|| Mesh { pos: self.pos.clone(), tri })
    }
    /// For each side of each triangle the other triangle on that edge;
    /// [`NONE`] unless exactly two run along it.
    fn mates(&self) -> Vec<[u32; 3]> {
        // the sides grouped by the lower vertex of their edge
        let mut start = vec![0u32; self.pos.len() + 1];
        let side = |t: &[u32; 3], k: usize| (t[k].min(t[(k + 1) % 3]), t[k].max(t[(k + 1) % 3]));
        for t in &self.tri {
            (0..3).for_each(|k| start[side(t, k).0 as usize] += 1);
        }
        let mut total = 0;
        for s in start.iter_mut() {
            total += *s;
            *s = total;
        }
        let mut list = vec![(0u32, 0u32, 0u32); total as usize];
        for (i, t) in self.tri.iter().enumerate() {
            for k in 0..3 {
                let (lo, hi) = side(t, k);
                let s = &mut start[lo as usize];
                *s -= 1;
                list[*s as usize] = (hi, i as u32, k as u32);
            }
        }
        let mut mates = vec![[NONE; 3]; self.tri.len()];
        for w in start.windows(2) {
            let g = &mut list[w[0] as usize..w[1] as usize];
            g.sort_unstable();
            for e in g.chunk_by(|a, b| a.0 == b.0) {
                if let [(_, i, k), (_, j, l)] = *e {
                    mates[i as usize][k as usize] = j;
                    mates[j as usize][l as usize] = i;
                }
            }
        }
        mates
    }
    /// Flip triangles so that every edge shared by exactly two triangles is
    /// traversed in opposite directions (call after [`Mesh::weld`]). Each
    /// connected patch keeps the orientation of the majority of its
    /// triangles. Returns true if anything was flipped.
    pub fn orient_consistently(&mut self) -> bool {
        let nt = self.tri.len();
        let mates = self.mates();
        // does triangle `t` run along a→b?
        let forward = |t: &[u32; 3], a: u32, b: u32| (0..3).any(|k| t[k] == a && t[(k + 1) % 3] == b);
        let mut flip = vec![false; nt];
        let mut seen = vec![false; nt];
        let mut changed = false;
        let mut patch = Vec::new();
        for start in 0..nt {
            if seen[start] {
                continue;
            }
            // flood fill one patch, deciding flips relative to `start`
            patch.clear();
            patch.push(start);
            seen[start] = true;
            let mut i = 0;
            while i < patch.len() {
                let ti = patch[i];
                i += 1;
                let t = self.tri[ti];
                for k in 0..3 {
                    let (a, b) = (t[k], t[(k + 1) % 3]);
                    let tj = mates[ti][k] as usize;
                    if tj == NONE as usize || seen[tj] {
                        continue; // boundary or non-manifold edge, or done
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
    /// Returns true if it was flipped.
    pub fn orient_outward(&mut self) -> bool {
        let inward = self.volume() < 0.0;
        if inward {
            self.flip();
        }
        inward
    }
    /// [`Mesh::orient_outward`] for each of the [`pieces`](Mesh::pieces) of a closed mesh.
    /// One inside the bounds of another may be its cavity, and stays as it is.
    /// Returns true if any was flipped.
    pub(crate) fn orient_pieces_outward(&mut self) -> bool {
        let mut pieces = self.pieces();
        if pieces.len() < 2 {
            return self.orient_outward();
        }
        let bounds: Vec<_> = pieces.iter().map(|p| p.bbox().unwrap_or_default()).collect();
        let within = |(lo, hi): (V3, V3), (from, to): (V3, V3)| lo.x >= from.x && lo.y >= from.y && lo.z >= from.z && hi.x <= to.x && hi.y <= to.y && hi.z <= to.z;
        let mut turned = false;
        for i in 0..pieces.len() {
            let inside = pieces[i].volume() < 0.0 && (0..bounds.len()).any(|j| j != i && within(bounds[i], bounds[j]));
            turned |= !inside && pieces[i].orient_outward();
        }
        if turned {
            *self = Mesh::default();
            pieces.iter().for_each(|p| self.append(p));
        }
        turned
    }
    /// Axis aligned box `[a,b]` (outward faces).
    pub fn cuboid(a: V3, b: V3) -> Mesh {
        let mut m = Mesh::default();
        for i in 0..8 {
            m.add_vertex(crate::math::v3(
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
    use crate::FxMap;

    #[test]
    fn pieces_share_no_vertex() {
        let mut m = Mesh::cuboid(V3::ZERO, v3(2., 3., 4.));
        let n = m.pos.len() as u32;
        let far = Mesh::cuboid(v3(5., 0., 0.), v3(6., 1., 1.));
        m.pos.extend(&far.pos);
        m.tri.extend(far.tri.iter().map(|t| t.map(|v| v + n)));
        m.tri.pop();
        let pieces = m.pieces();
        assert_eq!(pieces.len(), 2);
        assert!(pieces[0].is_closed() && !pieces[1].is_closed());
        assert!((pieces[0].volume() - 24.0).abs() < 1e-12);
        assert_eq!(pieces[1].tri.len(), 11);
        assert!(Mesh::default().pieces().is_empty());
    }

    #[test]
    fn pieces_are_turned_outward_but_not_a_cavity() {
        let mut m = Mesh::cuboid(V3::ZERO, v3(2., 2., 2.));
        m.flip();
        let mut cavity = Mesh::cuboid(v3(0.5, 0.5, 0.5), v3(1.5, 1.5, 1.5));
        cavity.flip();
        m.append(&cavity);
        m.append(&Mesh::cuboid(v3(5., 0., 0.), v3(6., 1., 1.)));
        assert!(m.orient_pieces_outward());
        assert!(m.is_closed());
        assert!((m.volume() - 8.0).abs() < 1e-12, "{}", m.volume());
        assert!(!m.orient_pieces_outward());
    }

    #[test]
    fn only_loose_needles_are_dropped() {
        let mut m = Mesh::cuboid(V3::ZERO, v3(2., 3., 4.));
        let add = |m: &mut Mesh, height: f64| {
            let n = m.pos.len() as u32;
            m.pos.extend([v3(5., 0., 0.), v3(6., 0., 0.), v3(5.5, height, 0.)]);
            m.tri.push([n, n + 1, n + 2]);
        };
        add(&mut m, 1e-7);
        add(&mut m, 1e-3);
        m.drop_loose_needles(1e-6);
        assert_eq!(m.tri.len(), 13);
        assert_eq!(m.tri[12], [11, 12, 13]);
    }

    #[test]
    fn flaps_are_dropped() {
        let cube = Mesh::cuboid(V3::ZERO, v3(1., 1., 1.));
        let mut m = cube.clone();
        // a flap that hangs on an edge of the cube, wound from different vertices
        let far = m.add_vertex(v3(2., 2., 0.));
        m.tri.insert(3, [0, 1, far]);
        m.tri.push([far, 1, 0]);
        // one side of a flap alone stays, and so does a triangle that is there twice
        let other = m.add_vertex(v3(3., 3., 0.));
        m.tri.extend([[0, 1, other], [1, other, 0]]);
        m.drop_flaps();
        assert_eq!(m.tri[..12], cube.tri[..]);
        assert_eq!(m.tri[12..], [[0, 1, other], [1, other, 0]]);
        let mut sheet = Mesh { tri: vec![[0, 1, 2], [1, 0, 2]], ..cube };
        sheet.drop_flaps();
        assert_eq!(sheet.tri.len(), 2);
    }
    #[test]
    fn cuboid_properties() {
        let m = Mesh::cuboid(V3::ZERO, v3(2., 3., 4.));
        assert!((m.volume() - 24.0).abs() < 1e-12);
        assert!((m.area() - 52.0).abs() < 1e-12);
        assert!(m.is_closed());
        assert_eq!(m.bbox(), Some((V3::ZERO, v3(2., 3., 4.))));
        assert_eq!(Mesh::default().volume(), 0.0);
    }

    #[test]
    fn volume_keeps_its_digits_far_from_the_origin() {
        // a 10 cm cube at map coordinates (UTM: 500 km east, 5000 km north)
        let at = v3(500_000.0, 5_000_000.0, 300.0);
        let m = Mesh::cuboid(at, at + v3(0.1, 0.1, 0.1));
        assert!((m.volume() - 1e-3).abs() < 1e-10, "{}", m.volume());
    }

    #[test]
    fn mirror_keeps_orientation() {
        let mut m = Mesh::cuboid(V3::ZERO, v3(1., 1., 1.));
        let mirror = Transform { x: -V3::X, ..Transform::IDENTITY };
        m.transform(&mirror);
        assert!(m.volume() > 0.0);
    }

    #[test]
    fn weld_merges_and_drops_degenerates() {
        let mut a = Mesh::cuboid(V3::ZERO, v3(1., 1., 1.));
        // split into a triangle soup
        let mut soup = Mesh::default();
        for t in &a.tri {
            let i = [soup.add_vertex(a.pos[t[0] as usize]), soup.add_vertex(a.pos[t[1] as usize]), soup.add_vertex(a.pos[t[2] as usize])];
            soup.tri.push(i);
        }
        let d = soup.add_vertex(v3(5., 5., 5.));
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
    fn t_junctions_are_sewn_along_open_edges_only() {
        // a triangle below y = 0 whose top edge meets two triangles above it at P1:
        // the long edge is open and P1, an end of open edges, splits it
        let mut m = Mesh::default();
        let [p0, p1, p2, q, r] = [v3(0., 0., 0.), v3(1., 0., 0.), v3(2., 0., 0.), v3(1., -1., 0.), v3(1., 1., 0.)].map(|p| m.add_vertex(p));
        m.tri = vec![[p0, q, p2], [p0, p1, r], [p1, p2, r]];
        // a vertex lying on the sewn edge P1-R belongs to no open edge: it splits nothing
        m.add_vertex(v3(1., 0.5, 0.));
        let open_edges = |m: &Mesh| {
            let mut e: FxMap<(u32, u32), i32> = FxMap::default();
            for t in &m.tri {
                for k in 0..3 {
                    let (a, b) = (t[k], t[(k + 1) % 3]);
                    *e.entry((a.min(b), a.max(b))).or_insert(0) += if a < b { 1 } else { -1 };
                }
            }
            e.values().filter(|&&v| v != 0).count()
        };
        assert_eq!(open_edges(&m), 7);
        let area = m.area();
        assert!(m.fix_t_junctions(1e-9));
        // the lower triangle became a fan of 4 around its centroid; the upper two are as they were
        assert_eq!(m.tri.len(), 6);
        assert_eq!(open_edges(&m), 4, "only the outline is open");
        assert!((m.area() - area).abs() < 1e-12);
        // nothing left to sew
        assert!(!m.fix_t_junctions(1e-9));
    }

    #[test]
    fn t_junction_with_needle_triangle() {
        // a boolean fragment left a zero-area needle along a cube edge: its
        // long side can't be split by its own middle vertex, so it must go
        let mut m = Mesh::cuboid(V3::ZERO, v3(1., 1., 1.));
        let t = m.tri[0];
        let (a, b) = (t[0], t[1]);
        let mid = m.add_vertex((m.pos[a as usize] + m.pos[b as usize]) * 0.5);
        m.tri.push([a, mid, b]);
        assert!(!m.is_closed());
        assert!(m.fix_t_junctions(1e-9));
        assert!(m.is_closed());
        assert!((m.volume() - 1.0).abs() < 1e-12);
    }

    /// Numbers that look random, the same on every run.
    fn noise(seed: &mut u64) -> u64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        *seed
    }

    /// A mesh of random triangles over a few grid points, so that vertices
    /// coincide, triangles degenerate and edges are shared any number of times.
    fn random_mesh(seed: &mut u64, tris: usize, side: u64) -> Mesh {
        let mut m = Mesh::default();
        for _ in 0..tris {
            let t = [0; 3].map(|_| {
                let c = [0; 3].map(|_| (noise(seed) % side) as f64 + (noise(seed) % 100) as f64 * 1e-9);
                m.add_vertex(if noise(seed).is_multiple_of(200) { v3(f64::NAN, 0., 0.) } else { v3(c[0], c[1], c[2]) })
            });
            m.tri.push(t);
            m.add_vertex(v3(9., 9., 9.)); // used by no triangle
        }
        m
    }

    #[test]
    fn rounding_is_that_of_the_library() {
        let mut seed = 7;
        let edge = [0.0, -0.0, 0.5, -0.5, 0.49999999999999994, 1.5, 2.5, -2.5, 4503599627370495.5, 9.2e18, 1e300, -1e300, f64::NAN, f64::INFINITY];
        let random = (0..100_000).map(|_| f64::from_bits(noise(&mut seed)));
        for x in edge.into_iter().chain(random) {
            assert_eq!(round_i64(x), x.round() as i64, "{x:e}");
        }
        for _ in 0..100_000 {
            let x = (noise(&mut seed) % 2_000_000) as f64 / 8.0 - 125_000.0;
            assert_eq!(round_i64(x), x.round() as i64, "{x}");
        }
    }

    #[test]
    fn weld_matches_a_map_of_cells() {
        let mut seed = 11;
        for (tris, side) in [(1, 2), (40, 2), (300, 3), (300, 30), (2000, 8)] {
            let m = random_mesh(&mut seed, tris, side);
            let eps = 1e-5;
            let mut firsts: FxMap<[i64; 3], V3> = FxMap::default();
            for (i, p) in m.pos.iter().enumerate() {
                if p.is_finite() && i % 4 != 3 {
                    firsts.entry([p.x, p.y, p.z].map(|c| (c * (1.0 / eps)).round() as i64)).or_insert(*p);
                }
            }
            let place = |i: u32| {
                let p = m.pos[i as usize];
                firsts.get(&[p.x, p.y, p.z].map(|c| (c * (1.0 / eps)).round() as i64)).filter(|_| p.is_finite())
            };
            let want: Vec<[V3; 3]> = m
                .tri
                .iter()
                .filter_map(|t| Some([*place(t[0])?, *place(t[1])?, *place(t[2])?]))
                .filter(|[a, b, c]| (*b - *a).cross(*c - *a).len() > eps * eps * 1e-6)
                .collect();
            let mut got = m.clone();
            got.weld(eps);
            assert_eq!(got.tri.iter().map(|t| t.map(|i| got.pos[i as usize])).collect::<Vec<_>>(), want);
            // numbered in the order of use, each once
            let mut next = 0;
            for &i in got.tri.iter().flatten() {
                assert!(i <= next);
                next = next.max(i + 1);
            }
            assert_eq!(next as usize, got.pos.len());
            // welding again and renumbering change nothing
            let mut again = got.clone();
            again.weld(eps);
            again.renumber();
            assert_eq!(again, got);
        }
    }

    #[test]
    fn edges_match_a_map_of_edges() {
        let mut seed = 5;
        // few vertices: groups longer than Edges::SORTED
        for (tris, side) in [(2, 2), (30, 2), (400, 2), (400, 4), (1500, 12)] {
            let mut m = random_mesh(&mut seed, tris, side);
            m.weld(1e-5);
            let mut sum: FxMap<(u32, u32), i32> = FxMap::default();
            let mut users: FxMap<(u32, u32), Vec<u32>> = FxMap::default();
            for (i, t) in m.tri.iter().enumerate() {
                for k in 0..3 {
                    let (a, b) = (t[k], t[(k + 1) % 3]);
                    *sum.entry((a.min(b), a.max(b))).or_insert(0) += if a < b { 1 } else { -1 };
                    users.entry((a.min(b), a.max(b))).or_default().push(i as u32);
                }
            }
            let e = Edges::new(m.pos.len(), m.tri.iter()).unwrap();
            let n = m.pos.len() as u32;
            for a in 0..n {
                for b in a + 1..n {
                    assert_eq!(e.is_open(b, a), sum.get(&(a, b)).is_some_and(|&v| v != 0));
                }
            }
            assert_eq!(e.all_sewn(), sum.values().all(|&v| v == 0));
            let mates = m.mates();
            for (i, t) in m.tri.iter().enumerate() {
                for k in 0..3 {
                    let (a, b) = (t[k], t[(k + 1) % 3]);
                    let u = &users[&(a.min(b), a.max(b))];
                    let want = if u.len() == 2 { u[0] + u[1] - i as u32 } else { NONE };
                    assert_eq!(mates[i][k], want);
                }
            }
        }
    }

    #[test]
    fn a_missing_vertex_is_not_closed() {
        let mut m = Mesh::cuboid(V3::ZERO, v3(1., 1., 1.));
        m.pos.pop();
        assert!(!m.is_closed());
    }

    #[test]
    fn a_crack_does_not_open_a_solid() {
        // the lid of a box, moved up by `gap`, and without a lid
        let lid = |gap: f64| {
            let mut m = Mesh::cuboid(V3::ZERO, v3(2.0, 1.0, 1.0));
            let up = |m: &Mesh, t: &[u32; 3]| t.iter().all(|&i| m.pos[i as usize].z == 1.0);
            let (top, rest): (Vec<_>, Vec<_>) = m.tri.iter().partition(|t| up(&m, t));
            m.tri = rest;
            for t in top {
                let c = t.map(|i| m.pos[i as usize] + v3(0.0, 0.0, gap)).map(|p| m.add_vertex(p));
                m.tri.push(c);
            }
            m.weld(1e-9);
            m
        };
        assert!(lid(0.0).is_closed());
        assert!(!lid(5e-4).is_closed() && lid(5e-4).is_solid(1e-3));
        assert!(!lid(5e-3).is_solid(1e-3));
        let mut open = lid(0.0);
        open.tri.truncate(10);
        assert!(!open.is_solid(1e-3));
        assert!(!Mesh::default().is_solid(1e-3));
    }
}
