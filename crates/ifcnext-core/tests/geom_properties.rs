//! Property tests: many random solids whose size is known exactly, built
//! through the whole kernel from IFC text. Each property draws its cases from
//! a fixed seed, so a failure prints the case and repeats on every run.
//!
//! Coordinates are often snapped to a coarse grid, so faces that touch, edges
//! that line up and holes that share a side come up often: these are the
//! cases where geometry kernels go wrong.

use ifcnext_core::geom::{Kernel, Settings, Shape};
use ifcnext_core::mesh::Mesh;
use ifcnext_core::Model;
use std::f64::consts::PI;
use std::fmt::Write;

/// How many random cases each property tries: 300, or `IFCNEXT_CASES` for a longer search.
fn cases() -> u64 {
    std::env::var("IFCNEXT_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(300)
}

/// xorshift: the same cases on every run.
struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    /// In [0, 1).
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    /// A multiple of `step` in [lo, hi].
    fn snapped(&mut self, lo: f64, hi: f64, step: f64) -> f64 {
        let n = ((hi - lo) / step).round() as u64;
        lo + step * self.below(n + 1) as f64
    }
    /// A random direction.
    fn direction(&mut self) -> [f64; 3] {
        loop {
            let v = [self.range(-1.0, 1.0), self.range(-1.0, 1.0), self.range(-1.0, 1.0)];
            let l = dot(v, v).sqrt();
            if (0.1..=1.0).contains(&l) {
                return v.map(|x| x / l);
            }
        }
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// A STEP real, always in plain decimal notation.
fn r(x: f64) -> String {
    // `{:.12}` always has a point; keep it and drop the trailing zeros
    format!("{x:.12}").trim_end_matches('0').to_string()
}

/// IFC text built up entity by entity, with fresh ids from 1000.
struct Ifc {
    data: String,
    next: u64,
    /// The axes `x`, `z` that every block is turned to, about the origin.
    turn: Option<([f64; 3], [f64; 3])>,
}
impl Ifc {
    fn new() -> Ifc {
        Ifc { data: String::new(), next: 1000, turn: None }
    }
    /// Adds `#id=<entity>` and returns `id`.
    fn add(&mut self, entity: impl AsRef<str>) -> u64 {
        let id = self.next;
        self.next += 1;
        writeln!(self.data, "#{id}={};", entity.as_ref()).unwrap();
        id
    }
    fn point2(&mut self, p: [f64; 2]) -> u64 {
        self.add(format!("IFCCARTESIANPOINT(({},{}))", r(p[0]), r(p[1])))
    }
    fn point3(&mut self, p: [f64; 3]) -> u64 {
        self.add(format!("IFCCARTESIANPOINT(({},{},{}))", r(p[0]), r(p[1]), r(p[2])))
    }
    fn direction(&mut self, d: [f64; 3]) -> u64 {
        self.add(format!("IFCDIRECTION(({},{},{}))", r(d[0]), r(d[1]), r(d[2])))
    }
    /// A closed polyline through `pts`, the first point repeated at the end unless `open_end`.
    fn polyline(&mut self, pts: &[[f64; 2]], open_end: bool) -> u64 {
        let mut ids: Vec<u64> = pts.iter().map(|p| self.point2(*p)).collect();
        if !open_end {
            ids.push(ids[0]);
        }
        let refs: Vec<String> = ids.iter().map(|i| format!("#{i}")).collect();
        self.add(format!("IFCPOLYLINE(({}))", refs.join(",")))
    }
    /// A placement at `at` with axis `z` and reference direction `x` (or the default axes).
    fn placement(&mut self, at: [f64; 3], axes: Option<([f64; 3], [f64; 3])>) -> u64 {
        let p = self.point3(at);
        match axes {
            None => self.add(format!("IFCAXIS2PLACEMENT3D(#{p},$,$)")),
            Some((z, x)) => {
                let (z, x) = (self.direction(z), self.direction(x));
                self.add(format!("IFCAXIS2PLACEMENT3D(#{p},#{z},#{x})"))
            }
        }
    }
    /// A block from `lo` to `hi`, along the axes, or turned by `turn`.
    fn block(&mut self, lo: [f64; 3], hi: [f64; 3]) -> u64 {
        let at = match self.turn {
            None => self.placement(lo, None),
            Some((x, z)) => {
                let y = cross(z, x);
                let p = [0, 1, 2].map(|k| lo[0] * x[k] + lo[1] * y[k] + lo[2] * z[k]);
                self.placement(p, Some((z, x)))
            }
        };
        self.add(format!("IFCBLOCK(#{at},{},{},{})", r(hi[0] - lo[0]), r(hi[1] - lo[1]), r(hi[2] - lo[2])))
    }
    /// A product of type `ty` with a body made of `item`; returns the product's id.
    fn product(&mut self, ty: &str, item: u64) -> u64 {
        let rep = self.add(format!("IFCSHAPEREPRESENTATION(#20,'Body','SweptSolid',(#{item}))"));
        let pds = self.add(format!("IFCPRODUCTDEFINITIONSHAPE($,$,(#{rep}))"));
        let id = self.next;
        self.add(format!("{ty}('{id:022}',$,'p{id}',$,$,#31,#{pds},$,$)"))
    }
    fn model(&self) -> Model {
        let text = format!(
            "ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('t.ifc','2026-01-01T00:00:00',(''),(''),'','','');
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#1=IFCPROJECT('1xS3BCk291UvhgP2a6eflL',$,'P',$,$,$,$,(#20),#10);
#10=IFCUNITASSIGNMENT((#11,#12));
#11=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);
#12=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);
#20=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-05,#21,$);
#21=IFCAXIS2PLACEMENT3D(#22,$,$);
#22=IFCCARTESIANPOINT((0.,0.,0.));
#23=IFCDIRECTION((0.,0.,1.));
#31=IFCLOCALPLACEMENT($,#21);
{}ENDSEC;
END-ISO-10303-21;
",
            self.data
        );
        Model::from_bytes(text.into_bytes()).unwrap()
    }
}

/// The mesh of product `id`, built with nothing reported; `None` if the kernel made no shape.
fn mesh_of(ifc: &Ifc, id: u64, case: &str) -> Option<Mesh> {
    let m = ifc.model();
    let (shapes, errors) = Kernel::new(&m, Settings::default()).shapes();
    assert!(errors.is_empty(), "{case}\nerrors: {errors:?}\n{}", ifc.data);
    let s: Option<&Shape> = shapes.iter().find(|s| s.id == id);
    s.map(|s| {
        assert!(s.warnings.is_empty(), "{case}\nwarnings: {:?}\n{}", s.warnings, ifc.data);
        s.world_mesh(1.0)
    })
}

/// A closed mesh of `want` volume, to `rel` (with a floor of 1e-9).
fn check_volume(m: &Mesh, want: f64, rel: f64, case: &str, ifc: &Ifc) {
    assert!(m.is_closed(), "{case}: not closed\n{}", ifc.data);
    let got = m.volume();
    assert!((got - want).abs() <= rel * want.abs() + 1e-9, "{case}: volume {got}, want {want}\n{}", ifc.data);
}

fn shoelace(pts: &[[f64; 2]]) -> f64 {
    let n = pts.len();
    (0..n).map(|i| pts[i][0] * pts[(i + 1) % n][1] - pts[(i + 1) % n][0] * pts[i][1]).sum::<f64>() / 2.0
}
fn perimeter(pts: &[[f64; 2]]) -> f64 {
    let n = pts.len();
    (0..n).map(|i| (pts[(i + 1) % n][0] - pts[i][0]).hypot(pts[(i + 1) % n][1] - pts[i][1])).sum()
}

/// A simple polygon of 3 to 14 corners, star-shaped round `c`, in either winding.
fn star(rng: &mut Rng) -> Vec<[f64; 2]> {
    let n = 3 + rng.below(12) as usize;
    let c = [rng.range(-5.0, 5.0), rng.range(-5.0, 5.0)];
    let scale = rng.range(0.05, 20.0);
    let mut pts: Vec<[f64; 2]> = (0..n)
        .map(|i| {
            let a = (i as f64 + 0.8 * rng.unit()) * 2.0 * PI / n as f64;
            let rad = scale * rng.range(0.3, 1.5);
            [c[0] + rad * a.cos(), c[1] + rad * a.sin()]
        })
        .collect();
    if rng.below(2) == 0 {
        pts.reverse();
    }
    pts
}

/// Any simple polygon extruded along any direction, placed in any frame, is a
/// closed solid of the polygon's area times the height, with caps and sides
/// adding up to the right surface area.
#[test]
fn extruded_polygons_have_the_area_times_the_height() {
    let mut rng = Rng::new(1);
    for case in 0..cases() {
        let pts = star(&mut rng);
        let (a, p) = (shoelace(&pts).abs(), perimeter(&pts));
        let depth = rng.range(0.01, 30.0);
        // the extrusion direction leans up to 60 degrees off the profile's normal
        let lean = if rng.below(4) == 0 { 0.0 } else { rng.range(0.0, PI / 3.0) };
        let turn = rng.range(0.0, 2.0 * PI);
        let dir = [lean.sin() * turn.cos(), lean.sin() * turn.sin(), lean.cos()];
        let z = rng.direction();
        let x = cross(z, rng.direction());
        let x = x.map(|v| v / dot(x, x).sqrt());
        let at = [rng.range(-1e3, 1e3), rng.range(-1e3, 1e3), rng.range(-1e3, 1e3)];
        let open_end = rng.below(4) == 0;
        let desc = format!("case {case}: {} corners, depth {depth}, lean {lean}, open end {open_end}", pts.len());

        let mut ifc = Ifc::new();
        let curve = ifc.polyline(&pts, open_end);
        let profile = ifc.add(format!("IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#{curve})"));
        let pos = ifc.placement(at, Some((z, x)));
        let d = ifc.direction(dir);
        let solid = ifc.add(format!("IFCEXTRUDEDAREASOLID(#{profile},#{pos},#{d},{})", r(depth)));
        let id = ifc.product("IFCCOLUMN", solid);
        let m = mesh_of(&ifc, id, &desc).unwrap_or_else(|| panic!("{desc}: no shape"));

        // the height is measured along the profile's normal
        check_volume(&m, a * depth * dir[2], 1e-7, &desc, &ifc);
        // each side is a parallelogram on an edge and the extrusion vector
        let v = dir.map(|c| c * depth);
        let sides: f64 = (0..pts.len())
            .map(|i| {
                let (p0, p1) = (pts[i], pts[(i + 1) % pts.len()]);
                let s = cross([p1[0] - p0[0], p1[1] - p0[1], 0.0], v);
                dot(s, s).sqrt()
            })
            .sum();
        let area = 2.0 * a + sides;
        let got = m.area();
        assert!((got - area).abs() <= 1e-7 * area, "{desc}: area {got}, want {area}");
        if lean == 0.0 {
            assert!((sides - p * depth).abs() <= 1e-9 * sides);
        }
    }
}

/// Area of the union of axis-aligned rectangles `[x0, y0, x1, y1]`, clipped to `clip`.
fn union_area(rects: &[[f64; 4]], clip: [f64; 4]) -> f64 {
    let mut xs: Vec<f64> = rects.iter().flat_map(|q| [q[0], q[2]]).chain([clip[0], clip[2]]).collect();
    let mut ys: Vec<f64> = rects.iter().flat_map(|q| [q[1], q[3]]).chain([clip[1], clip[3]]).collect();
    xs.sort_by(f64::total_cmp);
    ys.sort_by(f64::total_cmp);
    let mut sum = 0.0;
    for wx in xs.windows(2) {
        for wy in ys.windows(2) {
            let (cx, cy) = ((wx[0] + wx[1]) / 2.0, (wy[0] + wy[1]) / 2.0);
            let inside = |q: &[f64; 4]| q[0] < cx && cx < q[2] && q[1] < cy && cy < q[3];
            if inside(&clip) && rects.iter().any(inside) {
                sum += (wx[1] - wx[0]) * (wy[1] - wy[0]);
            }
        }
    }
    sum
}

/// A rectangle as a loop of four corners, in either winding.
fn loop_of(q: [f64; 4], reverse: bool) -> Vec<[f64; 2]> {
    let mut pts = vec![[q[0], q[1]], [q[2], q[1]], [q[2], q[3]], [q[0], q[3]]];
    if reverse {
        pts.reverse();
    }
    pts
}

/// A plate with rectangular holes keeps its outline minus the union of the
/// holes, even when holes overlap, touch, share sides or cross the outline.
#[test]
fn plates_lose_the_union_of_their_holes() {
    let mut rng = Rng::new(2);
    let mut tried = 0;
    for case in 0..cases() {
        let (w, h) = (rng.snapped(1.0, 4.0, 0.5), rng.snapped(1.0, 4.0, 0.5));
        let outline = [0.0, 0.0, w, h];
        let holes: Vec<[f64; 4]> = (0..1 + rng.below(4))
            .map(|_| {
                let (x0, y0) = (rng.snapped(-0.5, w, 0.25), rng.snapped(-0.5, h, 0.25));
                let (dx, dy) = (rng.snapped(0.25, 1.5, 0.25), rng.snapped(0.25, 1.5, 0.25));
                [x0, y0, x0 + dx, y0 + dy]
            })
            .collect();
        let left = w * h - union_area(&holes, outline);
        if left < 1e-9 {
            continue;
        }
        tried += 1;
        let depth = rng.snapped(0.1, 1.0, 0.1);
        let desc = format!("case {case}: outline {w} by {h}, holes {holes:?}");

        let mut ifc = Ifc::new();
        let outer = loop_of(outline, rng.below(2) == 0);
        let outer = ifc.polyline(&outer, false);
        let inner: Vec<String> = holes
            .iter()
            .map(|q| {
                let pts = loop_of(*q, rng.below(2) == 0);
                format!("#{}", ifc.polyline(&pts, false))
            })
            .collect();
        let profile = ifc.add(format!("IFCARBITRARYPROFILEDEFWITHVOIDS(.AREA.,$,#{outer},({}))", inner.join(",")));
        let solid = ifc.add(format!("IFCEXTRUDEDAREASOLID(#{profile},#21,#23,{})", r(depth)));
        let id = ifc.product("IFCPLATE", solid);
        let m = mesh_of(&ifc, id, &desc).unwrap_or_else(|| panic!("{desc}: no shape"));
        check_volume(&m, left * depth, 1e-7, &desc, &ifc);
    }
    assert!(tried > cases() / 2, "only {tried} cases had something left");
}

/// Volume of the union of axis-aligned boxes `[lo, hi]` inside `clip`.
fn union_volume(boxes: &[[[f64; 3]; 2]], clip: [[f64; 3]; 2]) -> f64 {
    let axis = |k: usize| {
        let mut v: Vec<f64> = boxes.iter().flat_map(|b| [b[0][k], b[1][k]]).chain([clip[0][k], clip[1][k]]).collect();
        v.sort_by(f64::total_cmp);
        v.dedup();
        v
    };
    let (xs, ys, zs) = (axis(0), axis(1), axis(2));
    let mut sum = 0.0;
    for wx in xs.windows(2) {
        for wy in ys.windows(2) {
            for wz in zs.windows(2) {
                let c = [(wx[0] + wx[1]) / 2.0, (wy[0] + wy[1]) / 2.0, (wz[0] + wz[1]) / 2.0];
                let inside = |b: &[[f64; 3]; 2]| (0..3).all(|k| b[0][k] < c[k] && c[k] < b[1][k]);
                if inside(&clip) && boxes.iter().any(inside) {
                    sum += (wx[1] - wx[0]) * (wy[1] - wy[0]) * (wz[1] - wz[0]);
                }
            }
        }
    }
    sum
}

/// Random axes `x`, `z` for [`Ifc::turn`], or none in a third of the cases.
fn random_turn(rng: &mut Rng) -> Option<([f64; 3], [f64; 3])> {
    if rng.below(3) == 0 {
        return None;
    }
    let z = rng.direction();
    let x = cross(z, rng.direction());
    Some((x.map(|v| v / dot(x, x).sqrt()), z))
}

fn box_volume(b: [[f64; 3]; 2]) -> f64 {
    (0..3).map(|k| b[1][k] - b[0][k]).product()
}

/// A random box on a grid of 0.25, so faces of two boxes often coincide.
fn grid_box(rng: &mut Rng, lo: f64, hi: f64) -> [[f64; 3]; 2] {
    let (mut b0, mut b1) = ([0.0; 3], [0.0; 3]);
    for (l, h) in b0.iter_mut().zip(&mut b1) {
        *l = rng.snapped(lo, hi - 0.25, 0.25);
        *h = rng.snapped(*l + 0.25, hi, 0.25);
    }
    [b0, b1]
}

/// Union, difference and intersection of two blocks have the volume the
/// boxes give, also when faces coincide or one block holds the other.
#[test]
fn boolean_results_of_blocks_have_the_volume_of_their_boxes() {
    let mut rng = Rng::new(3);
    let mut tried = [0; 3];
    for case in 0..cases() {
        let a = grid_box(&mut rng, 0.0, 2.0);
        let b = if rng.below(3) == 0 {
            grid_box(&mut rng, 0.0, 2.0)
        } else {
            // round a grid point inside `a`, so the two overlap or share faces
            let mut b = [[0.0; 3]; 2];
            for k in 0..3 {
                let mid = rng.snapped(a[0][k], a[1][k], 0.25);
                b[0][k] = rng.snapped(mid - 1.0, mid, 0.25);
                b[1][k] = rng.snapped(mid, mid + 1.0, 0.25).max(b[0][k] + 0.25);
            }
            b
        };
        let op = rng.below(3) as usize;
        let both = union_volume(&[b], a);
        let want = match op {
            0 => box_volume(a) + box_volume(b) - both,
            1 => box_volume(a) - both,
            _ => both,
        };
        let name = ["UNION", "DIFFERENCE", "INTERSECTION"][op];
        let mut ifc = Ifc::new();
        ifc.turn = random_turn(&mut rng);
        let desc = format!("case {case}: {a:?} {name} {b:?}, turned {:?}", ifc.turn);

        let (ia, ib) = (ifc.block(a[0], a[1]), ifc.block(b[0], b[1]));
        let item = ifc.add(format!("IFCBOOLEANRESULT(.{name}.,#{ia},#{ib})"));
        let id = ifc.product("IFCBUILDINGELEMENTPROXY", item);
        if want < 1e-9 {
            // nothing is left, and the kernel says so
            let (shapes, errors) = Kernel::new(&ifc.model(), Settings::default()).shapes();
            let said = errors.iter().any(|(_, e)| e.to_string().contains("nothing is left"));
            let empty = shapes.iter().filter(|s| s.id == id).all(|s| s.world_mesh(1.0).volume().abs() < 1e-9);
            assert!(said || (errors.is_empty() && empty), "{desc}: {errors:?}");
            continue;
        }
        // separate blocks in a union stay two pieces; each is closed
        let m = mesh_of(&ifc, id, &desc).unwrap_or_else(|| panic!("{desc}: no shape"));
        tried[op] += 1;
        check_volume(&m, want, 1e-7, &desc, &ifc);
    }
    assert!(tried.iter().all(|&n| n > cases() / 10), "too few cases of an operation: {tried:?}");
}

/// A wall with openings loses the union of the openings inside it, also when
/// openings overlap, touch each other or stick out of the wall.
#[test]
fn walls_lose_the_union_of_their_openings() {
    let mut rng = Rng::new(4);
    let mut tried = 0;
    for case in 0..cases() {
        let wall = [[0.0, 0.0, 0.0], [rng.snapped(1.0, 3.0, 0.25), rng.snapped(0.25, 1.0, 0.25), rng.snapped(1.0, 3.0, 0.25)]];
        let openings: Vec<[[f64; 3]; 2]> = (0..1 + rng.below(4)).map(|_| grid_box(&mut rng, -0.5, 3.5)).collect();
        let want = box_volume(wall) - union_volume(&openings, wall);
        if want < 1e-9 {
            continue;
        }
        let mut ifc = Ifc::new();
        ifc.turn = random_turn(&mut rng);
        let desc = format!("case {case}: wall {wall:?}, openings {openings:?}, turned {:?}", ifc.turn);

        let body = ifc.block(wall[0], wall[1]);
        let id = ifc.product("IFCWALL", body);
        for o in &openings {
            let b = ifc.block(o[0], o[1]);
            let hole = ifc.product("IFCOPENINGELEMENT", b);
            let n = ifc.next;
            ifc.add(format!("IFCRELVOIDSELEMENT('{n:022}',$,$,$,#{id},#{hole})"));
        }
        let Some(m) = mesh_of(&ifc, id, &desc) else { panic!("{desc}: no shape") };
        tried += 1;
        check_volume(&m, want, 1e-7, &desc, &ifc);
    }
    assert!(tried > cases() / 2, "only {tried} cases had something left");
}

/// Moving and turning a product moves its mesh and leaves its volume and area alone.
#[test]
fn placements_keep_volume_and_area() {
    let mut rng = Rng::new(5);
    for case in 0..cases() {
        let pts = star(&mut rng);
        let depth = rng.range(0.1, 5.0);
        let z = rng.direction();
        let x = cross(z, rng.direction());
        let x = x.map(|v| v / dot(x, x).sqrt());
        let at = [rng.range(-1e4, 1e4), rng.range(-1e4, 1e4), rng.range(-50.0, 50.0)];
        let desc = format!("case {case}: {} corners at {at:?}", pts.len());

        let solid_of = |ifc: &mut Ifc| {
            let curve = ifc.polyline(&pts, false);
            let profile = ifc.add(format!("IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#{curve})"));
            ifc.add(format!("IFCEXTRUDEDAREASOLID(#{profile},#21,#23,{})", r(depth)))
        };
        let mut plain = Ifc::new();
        let solid = solid_of(&mut plain);
        let id = plain.product("IFCCOLUMN", solid);
        let m0 = mesh_of(&plain, id, &desc).unwrap();

        // the same solid under a product placement of its own
        let mut moved = Ifc::new();
        let solid = solid_of(&mut moved);
        let pos = moved.placement(at, Some((z, x)));
        let lp = moved.add(format!("IFCLOCALPLACEMENT(#31,#{pos})"));
        let rep = moved.add(format!("IFCSHAPEREPRESENTATION(#20,'Body','SweptSolid',(#{solid}))"));
        let pds = moved.add(format!("IFCPRODUCTDEFINITIONSHAPE($,$,(#{rep}))"));
        let id = moved.next;
        moved.add(format!("IFCCOLUMN('{id:022}',$,'p',$,$,#{lp},#{pds},$,$)"));
        let m1 = mesh_of(&moved, id, &desc).unwrap();

        check_volume(&m1, m0.volume(), 1e-7, &desc, &moved);
        let (a0, a1) = (m0.area(), m1.area());
        assert!((a0 - a1).abs() <= 1e-7 * a0, "{desc}: area {a1}, want {a0}");
        // the bounding box of the moved mesh holds the moved corners of the profile
        let (lo, hi) = m1.bbox().unwrap();
        let y = cross(z, x);
        for p in &pts {
            for h in [0.0, depth] {
                let q: Vec<f64> = (0..3).map(|k| at[k] + p[0] * x[k] + p[1] * y[k] + h * z[k]).collect();
                let tol = 1e-6 * (1.0 + at.iter().fold(0.0f64, |m, v| m.max(v.abs())));
                assert!(
                    lo.x - tol <= q[0] && q[0] <= hi.x + tol && lo.y - tol <= q[1] && q[1] <= hi.y + tol && lo.z - tol <= q[2] && q[2] <= hi.z + tol,
                    "{desc}: corner {q:?} outside {lo:?} {hi:?}"
                );
            }
        }
    }
}

#[test]
fn reals_are_written_in_plain_decimals() {
    assert_eq!(r(1.0), "1.");
    assert_eq!(r(-0.25), "-0.25");
    assert_eq!(r(1.2e-7), "0.00000012");
    assert_eq!(r(1e-13), "0.");
}
