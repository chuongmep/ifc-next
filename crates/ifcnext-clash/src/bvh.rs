//! A bounding volume hierarchy over the triangles of one element: the narrow
//! phase only looks at triangle pairs whose boxes meet.

use crate::geo::{closest_on_triangle, ray_hits, triangle_distance, Aabb};
use ifcnext::math::V3;

/// Distances up to this (metres) are contact: the search for anything
/// closer stops there (faces that touch rarely measure exactly 0).
pub const CONTACT: f64 = 1e-6;

/// Triangles per leaf.
const LEAF: usize = 4;

#[derive(Clone, Copy, Debug)]
struct Node {
    bb: Aabb,
    /// Leaf: first triangle. Inner: index of the left child (the right one follows it).
    first: u32,
    /// Triangles in a leaf; 0 for an inner node.
    count: u32,
}

/// Triangles in world coordinates, reordered so each leaf is a range.
pub struct Bvh {
    pub tris: Vec<[V3; 3]>,
    /// Box of each triangle.
    boxes: Vec<Aabb>,
    /// Plane of each triangle: unit normal and offset (zero normal when degenerate).
    planes: Vec<(V3, f64)>,
    nodes: Vec<Node>,
}

/// Node pairs by distance, nearest first.
type Queue = std::collections::BinaryHeap<(std::cmp::Reverse<u64>, u32, u32)>;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// A stack on the call's own stack, past `N` on the heap (deep trees only).
struct Stack<T: Copy + Default, const N: usize> {
    fixed: [T; N],
    len: usize,
    more: Vec<T>,
}

impl<T: Copy + Default, const N: usize> Stack<T, N> {
    fn new(first: T) -> Self {
        let mut s = Stack { fixed: [T::default(); N], len: 0, more: Vec::new() };
        s.push(first);
        s
    }
    #[inline]
    fn push(&mut self, v: T) {
        if self.len < N {
            self.fixed[self.len] = v;
            self.len += 1;
        } else {
            self.more.push(v);
        }
    }
    #[inline]
    fn pop(&mut self) -> Option<T> {
        if let Some(v) = self.more.pop() {
            return Some(v);
        }
        if self.len == 0 {
            return None;
        }
        self.len -= 1;
        Some(self.fixed[self.len])
    }
    fn extend<const K: usize>(&mut self, vs: [T; K]) {
        for v in vs {
            self.push(v);
        }
    }
}

/// Slack on plane tests, for rounding.
const SLACK: f64 = 1e-9;

fn tri_box(t: &[V3; 3]) -> Aabb {
    Aabb::of(t)
}

/// Three times the centre of a triangle: enough to compare them, without rounding.
fn tri_centre(t: &[V3; 3]) -> V3 {
    t[0] + t[1] + t[2]
}

impl Bvh {
    pub fn new(mut tris: Vec<[V3; 3]>) -> Bvh {
        let mut nodes = Vec::with_capacity(2 * tris.len() / LEAF + 1);
        if !tris.is_empty() {
            let n = tris.len();
            nodes.push(Node { bb: Aabb::EMPTY, first: 0, count: 0 });
            build(&mut tris, &mut nodes, 0, 0, n, &tri_box, &tri_centre);
        }
        let boxes = tris.iter().map(tri_box).collect();
        let planes = tris
            .iter()
            .map(|t| match (t[1] - t[0]).cross(t[2] - t[0]).normalized() {
                Some(n) => (n, n.dot(t[0])),
                None => (V3::ZERO, 0.0),
            })
            .collect();
        Bvh { tris, boxes, planes, nodes }
    }

    /// Distance from box `b` to the plane of triangle `i` (0 when it crosses it).
    #[inline]
    fn plane_gap(&self, i: usize, b: &Aabb) -> f64 {
        let (n, d) = self.planes[i];
        let c = b.center();
        let h = b.size() * 0.5;
        let r = h.x * n.x.abs() + h.y * n.y.abs() + h.z * n.z.abs();
        ((n.dot(c) - d).abs() - r).max(0.0)
    }

    /// Whether some triangle of leaf `n` comes within `bound` of box `b`, by
    /// its box and by its plane: a big slanted face has a box far larger than
    /// itself, its plane is what tells it is far.
    #[inline]
    fn leaf_near(&self, n: &Node, b: &Aabb, bound: f64) -> bool {
        (n.first..n.first + n.count).any(|i| self.boxes[i as usize].distance(b) <= bound && self.plane_gap(i as usize, b) <= bound + SLACK)
    }

    pub fn bbox(&self) -> Aabb {
        self.nodes.first().map_or(Aabb::EMPTY, |n| n.bb)
    }

    /// Call `f(i, j)` for every triangle `i` of `self` and `j` of `o` whose
    /// boxes, grown by `pad`, overlap; stop when `f` returns false.
    pub fn pairs(&self, o: &Bvh, pad: f64, mut f: impl FnMut(usize, usize) -> bool) {
        if self.nodes.is_empty() || o.nodes.is_empty() {
            return;
        }
        let mut stack: Stack<(u32, u32), 128> = Stack::new((0, 0));
        while let Some((a, b)) = stack.pop() {
            let (na, nb) = (self.nodes[a as usize], o.nodes[b as usize]);
            if !na.bb.overlaps(&nb.bb, pad) {
                continue;
            }
            match (na.count > 0, nb.count > 0) {
                (true, true) => {
                    for i in na.first..na.first + na.count {
                        let bi = self.boxes[i as usize];
                        if !bi.overlaps(&nb.bb, pad) || self.plane_gap(i as usize, &nb.bb) > pad + SLACK {
                            continue;
                        }
                        for j in nb.first..nb.first + nb.count {
                            let bj = &o.boxes[j as usize];
                            if bi.overlaps(bj, pad) && self.plane_gap(i as usize, bj) <= pad + SLACK && o.plane_gap(j as usize, &bi) <= pad + SLACK && !f(i as usize, j as usize) {
                                return;
                            }
                        }
                    }
                }
                // split the larger node; a leaf whose faces all miss the other node ends here
                (false, true) => {
                    if o.leaf_near(&nb, &na.bb, pad) {
                        stack.extend([(na.first, b), (na.first + 1, b)]);
                    }
                }
                (true, false) => {
                    if self.leaf_near(&na, &nb.bb, pad) {
                        stack.extend([(a, nb.first), (a, nb.first + 1)]);
                    }
                }
                (false, false) => {
                    if half_surface_area(&na.bb) >= half_surface_area(&nb.bb) {
                        stack.extend([(na.first, b), (na.first + 1, b)]);
                    } else {
                        stack.extend([(a, nb.first), (a, nb.first + 1)]);
                    }
                }
            }
        }
    }

    /// Smallest distance between the two meshes if it is below `limit`,
    /// with a closest pair of points. Node pairs are visited nearest first,
    /// so the bound tightens early and most of the meshes are never opened.
    pub fn distance(&self, o: &Bvh, limit: f64) -> Option<(f64, V3, V3)> {
        // each thread keeps its queue (see `overlap` on why)
        thread_local!(static HEAP: std::cell::RefCell<Queue> = const { std::cell::RefCell::new(BinaryHeap::new()) });
        HEAP.with(|h| {
            let mut heap = h.borrow_mut();
            heap.clear();
            let r = self.distance_in(o, limit, &mut heap);
            if heap.capacity() > 1 << 16 {
                *heap = BinaryHeap::new();
            }
            r
        })
    }

    fn distance_in(&self, o: &Bvh, limit: f64, heap: &mut Queue) -> Option<(f64, V3, V3)> {
        if self.nodes.is_empty() || o.nodes.is_empty() {
            return None;
        }
        // f64 >= 0 orders like its bits
        let k = |d: f64| Reverse(d.to_bits());
        let mut best: Option<(f64, V3, V3)> = None;
        let mut bound = limit;
        let d0 = self.nodes[0].bb.distance(&o.nodes[0].bb);
        if d0 >= bound {
            return None;
        }
        heap.push((k(d0), 0u32, 0u32));
        while let Some((Reverse(bits), a, b)) = heap.pop() {
            if f64::from_bits(bits) >= bound {
                break;
            }
            let (na, nb) = (self.nodes[a as usize], o.nodes[b as usize]);
            let push = |x: u32, y: u32, heap: &mut Queue| {
                let d = self.nodes[x as usize].bb.distance(&o.nodes[y as usize].bb);
                if d < bound {
                    heap.push((k(d), x, y));
                }
            };
            match (na.count > 0, nb.count > 0) {
                (true, true) => {
                    for i in na.first..na.first + na.count {
                        let (ti, bi) = (&self.tris[i as usize], self.boxes[i as usize]);
                        if self.plane_gap(i as usize, &nb.bb) >= bound {
                            continue;
                        }
                        for j in nb.first..nb.first + nb.count {
                            let bj = &o.boxes[j as usize];
                            if bi.distance(bj) >= bound || self.plane_gap(i as usize, bj) >= bound || o.plane_gap(j as usize, &bi) >= bound {
                                continue;
                            }
                            let (d, p, q) = triangle_distance(ti, &o.tris[j as usize]);
                            if d < bound {
                                bound = d;
                                best = Some((d, p, q));
                                if d <= CONTACT {
                                    return best;
                                }
                            }
                        }
                    }
                }
                (false, true) => {
                    if o.leaf_near(&nb, &na.bb, bound) {
                        (0..2).for_each(|c| push(na.first + c, b, heap));
                    }
                }
                (true, false) => {
                    if self.leaf_near(&na, &nb.bb, bound) {
                        (0..2).for_each(|c| push(a, nb.first + c, heap));
                    }
                }
                (false, false) => {
                    if half_surface_area(&na.bb) >= half_surface_area(&nb.bb) {
                        (0..2).for_each(|c| push(na.first + c, b, heap));
                    } else {
                        (0..2).for_each(|c| push(a, nb.first + c, heap));
                    }
                }
            }
        }
        best
    }

    /// Whether some triangle comes within `limit` of `p`.
    pub fn is_near(&self, p: V3, limit: f64) -> bool {
        let at = Aabb::of(&[p]);
        let mut stack: Stack<u32, 96> = Stack::new(0);
        while let Some(n) = stack.pop() {
            let Some(node) = self.nodes.get(n as usize).filter(|n| n.bb.distance(&at) <= limit) else { continue };
            if node.count == 0 {
                stack.extend([node.first, node.first + 1]);
            } else if self.tris[node.first as usize..][..node.count as usize].iter().any(|t| (closest_on_triangle(p, t[0], t[1], t[2]) - p).len() <= limit) {
                return true;
            }
        }
        false
    }

    /// Whether `p` lies inside the mesh (a closed one): ray parity along a
    /// direction no model axis is likely to follow.
    pub fn inside(&self, p: V3) -> bool {
        if self.nodes.is_empty() || !self.nodes[0].bb.contains(p) {
            return false;
        }
        let d = V3 { x: 0.5773, y: 0.5774, z: 0.5777 };
        let inv = V3 { x: 1.0 / d.x, y: 1.0 / d.y, z: 1.0 / d.z };
        let mut hits = 0usize;
        let mut stack: Stack<u32, 96> = Stack::new(0);
        while let Some(n) = stack.pop() {
            let node = self.nodes[n as usize];
            if !ray_box(p, inv, &node.bb) {
                continue;
            }
            if node.count > 0 {
                for i in node.first..node.first + node.count {
                    let t = &self.tris[i as usize];
                    if ray_hits(p, d, t[0], t[1], t[2]) {
                        hits += 1;
                    }
                }
            } else {
                stack.extend([node.first, node.first + 1]);
            }
        }
        hits % 2 == 1
    }
}

fn half_surface_area(b: &Aabb) -> f64 {
    let s = b.size();
    // not the volume: flat boxes still split
    s.x * s.y + s.y * s.z + s.z * s.x
}

/// Slab test for a ray starting inside or before the box (t >= 0).
fn ray_box(o: V3, inv: V3, b: &Aabb) -> bool {
    let (mut t0, mut t1) = (0.0f64, f64::INFINITY);
    for (o, inv, lo, hi) in [(o.x, inv.x, b.lo.x, b.hi.x), (o.y, inv.y, b.lo.y, b.hi.y), (o.z, inv.z, b.lo.z, b.hi.z)] {
        let (a, c) = ((lo - o) * inv, (hi - o) * inv);
        t0 = t0.max(a.min(c));
        t1 = t1.min(a.max(c));
    }
    t0 <= t1
}

/// The tree over `items[first..first + count]` in `nodes[at]`; reorders the items so that each leaf is a range.
/// `centre` may be any multiple of the centre.
fn build<T>(items: &mut [T], nodes: &mut Vec<Node>, at: usize, first: usize, count: usize, bounds: &impl Fn(&T) -> Aabb, centre: &impl Fn(&T) -> V3) {
    let part = &mut items[first..first + count];
    let bb = part.iter().fold(Aabb::EMPTY, |b, t| b.union(bounds(t)));
    if count <= LEAF {
        nodes[at] = Node { bb, first: first as u32, count: count as u32 };
        return;
    }
    // split at the median centre along the longest axis of the centres; the third keeps the choice
    // between axes of one length, and with it the point given for faces that are equally near everywhere
    let s = part.iter().fold(Aabb::EMPTY, |b, t| b.with(centre(t) * (1.0 / 3.0))).size();
    let along: fn(V3) -> f64 = if s.x >= s.y && s.x >= s.z {
        |c| c.x
    } else if s.y >= s.z {
        |c| c.y
    } else {
        |c| c.z
    };
    let mid = count / 2;
    part.select_nth_unstable_by(mid, |a, b| along(centre(a)).total_cmp(&along(centre(b))));
    let left = nodes.len();
    nodes.push(Node { bb: Aabb::EMPTY, first: 0, count: 0 });
    nodes.push(Node { bb: Aabb::EMPTY, first: 0, count: 0 });
    nodes[at] = Node { bb, first: left as u32, count: 0 };
    build(items, nodes, left, first, mid, bounds, centre);
    build(items, nodes, left + 1, first + mid, count - mid, bounds, centre);
}

/// Boxes in a tree, to find those near another box in any direction.
pub struct BoxTree {
    /// Each box with its number, reordered so that each leaf is a range.
    boxes: Vec<(Aabb, usize)>,
    nodes: Vec<Node>,
}

impl BoxTree {
    /// A tree over boxes, each with a number that the caller knows it by.
    pub fn new(mut boxes: Vec<(Aabb, usize)>) -> BoxTree {
        let mut nodes = vec![];
        if !boxes.is_empty() {
            let n = boxes.len();
            nodes.push(Node { bb: Aabb::EMPTY, first: 0, count: 0 });
            build(&mut boxes, &mut nodes, 0, 0, n, &|b| b.0, &|b| b.0.center());
        }
        BoxTree { boxes, nodes }
    }

    /// Call `f` with the number of every box that meets `b` when both grow by `pad`; stop when it returns false.
    pub fn near(&self, b: &Aabb, pad: f64, mut f: impl FnMut(usize) -> bool) {
        if self.nodes.is_empty() {
            return;
        }
        let mut stack: Stack<u32, 64> = Stack::new(0);
        while let Some(at) = stack.pop() {
            let n = self.nodes[at as usize];
            if !n.bb.overlaps(b, pad) {
                continue;
            }
            if n.count == 0 {
                stack.extend([n.first, n.first + 1]);
                continue;
            }
            for (other, number) in &self.boxes[n.first as usize..(n.first + n.count) as usize] {
                if other.overlaps(b, pad) && !f(*number) {
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ifcnext::math::v3;
    use ifcnext::mesh::Mesh;

    fn bvh(m: &Mesh) -> Bvh {
        Bvh::new(m.tri.iter().map(|t| [m.pos[t[0] as usize], m.pos[t[1] as usize], m.pos[t[2] as usize]]).collect())
    }

    #[test]
    fn inside_and_distance_of_boxes() {
        let a = bvh(&Mesh::cuboid(v3(0., 0., 0.), v3(1., 1., 1.)));
        assert!(a.inside(v3(0.5, 0.5, 0.5)));
        assert!(!a.inside(v3(1.5, 0.5, 0.5)));
        assert!(!a.inside(v3(0.5, 0.5, -0.1)));
        let b = bvh(&Mesh::cuboid(v3(1.25, 0., 0.), v3(2., 1., 1.)));
        let (d, _, _) = a.distance(&b, 1.0).unwrap();
        assert!((d - 0.25).abs() < 1e-12, "{d}");
        assert!(a.distance(&b, 0.2).is_none());
        let mut n = 0;
        a.pairs(&b, 0.3, |_, _| {
            n += 1;
            true
        });
        assert!(n > 0);
    }
}
