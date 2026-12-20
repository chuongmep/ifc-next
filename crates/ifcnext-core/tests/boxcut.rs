//! Openings through box-shaped walls and slabs take the exact rectilinear
//! fast path (geom/boxcut.rs): the result must be a closed solid with the
//! analytic volume, the same volume as the BSP boolean, and few triangles.
//! Cases it does not handle must give exactly the BSP output.

use ifcnext_core::geom::{boolean, repair, Kernel, BooleanOp, Settings, Shape};
use ifcnext_core::math::{v3, Transform, V3};
use ifcnext_core::mesh::Mesh;
use ifcnext_core::Model;
use std::fmt::Write;

/// An IFC4 model (millimetres) with one host product `#100` and openings.
#[derive(Clone)]
struct Ifc {
    text: String,
    next: u64,
    /// Id of the last extruded solid written.
    solid: u64,
}

impl Ifc {
    fn new() -> Ifc {
        let text = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t.ifc','',(''),(''),'','','');\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
#1=IFCPROJECT('0000000000000000000001',$,'P',$,$,$,$,(#20),#10);\n#10=IFCUNITASSIGNMENT((#11,#12));\n#11=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
#12=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);\n#20=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-05,#21,$);\n#21=IFCAXIS2PLACEMENT3D(#22,$,$);\n\
#22=IFCCARTESIANPOINT((0.,0.,0.));\n#23=IFCDIRECTION((0.,0.,1.));\n#25=IFCGEOMETRICREPRESENTATIONSUBCONTEXT('Body','Model',*,*,*,*,#20,$,.MODEL_VIEW.,$);\n"
            .to_string();
        Ifc { text, next: 1000, solid: 0 }
    }

    fn id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    /// Local placement at `o` relative to `rel`, x axis rotated by `angle` about z.
    fn placement(&mut self, rel: Option<u64>, o: V3, angle: f64) -> u64 {
        let (p, x, a, lp) = (self.id(), self.id(), self.id(), self.id());
        let rel = rel.map_or("$".to_string(), |r| format!("#{r}"));
        writeln!(self.text, "#{p}=IFCCARTESIANPOINT(({:?},{:?},{:?}));\n#{x}=IFCDIRECTION(({:?},{:?},0.));\n#{a}=IFCAXIS2PLACEMENT3D(#{p},#23,#{x});\n#{lp}=IFCLOCALPLACEMENT({rel},#{a});", o.x, o.y, o.z, angle.cos(), angle.sin()).unwrap();
        lp
    }

    /// Product definition shape of the box `[0, d]`, as an extruded rectangle.
    fn box_rep(&mut self, d: V3) -> u64 {
        let (c, a2, prof, sol, rep, pds) = (self.id(), self.id(), self.id(), self.id(), self.id(), self.id());
        writeln!(self.text, "#{c}=IFCCARTESIANPOINT(({:?},{:?}));\n#{a2}=IFCAXIS2PLACEMENT2D(#{c},$);\n#{prof}=IFCRECTANGLEPROFILEDEF(.AREA.,$,#{a2},{:?},{:?});\n#{sol}=IFCEXTRUDEDAREASOLID(#{prof},#21,#23,{:?});\n#{rep}=IFCSHAPEREPRESENTATION(#25,'Body','SweptSolid',(#{sol}));\n#{pds}=IFCPRODUCTDEFINITIONSHAPE($,$,(#{rep}));", d.x / 2.0, d.y / 2.0, d.x, d.y, d.z).unwrap();
        self.solid = sol;
        pds
    }

    /// Host `#100` of type `ty`: the box `[0, d]` placed at `o`, rotated by `angle`.
    fn host(mut self, ty: &str, d: V3, o: V3, angle: f64) -> Ifc {
        let lp = self.placement(None, o, angle);
        let pds = self.box_rep(d);
        writeln!(self.text, "#100={ty}('0000000000000000000100',$,'Host',$,$,#{lp},#{pds},$,$);\n#101=IFCLOCALPLACEMENT(#{lp},#21);").unwrap();
        self
    }

    fn void(&mut self, pds: u64, lp: u64) {
        let (op, rel) = (self.id(), self.id());
        writeln!(self.text, "#{op}=IFCOPENINGELEMENT('{op:022}',$,$,$,$,#{lp},#{pds},$,.OPENING.);\n#{rel}=IFCRELVOIDSELEMENT('{rel:022}',$,$,$,#100,#{op});").unwrap();
    }

    /// Opening: the box `[lo, hi]` in host coordinates.
    fn opening(mut self, lo: V3, hi: V3) -> Ifc {
        let lp = self.placement(Some(101), lo, 0.0);
        let pds = self.box_rep(hi - lo);
        self.void(pds, lp);
        self
    }

    /// Opening whose body is an open surface (one triangle).
    fn open_opening(mut self) -> Ifc {
        let (pl, fs, rep, pds) = (self.id(), self.id(), self.id(), self.id());
        writeln!(self.text, "#{pl}=IFCCARTESIANPOINTLIST3D(((0.,-500.,0.),(100.,-500.,0.),(0.,500.,100.)),$);\n#{fs}=IFCTRIANGULATEDFACESET(#{pl},$,.F.,((1,2,3)),$);\n#{rep}=IFCSHAPEREPRESENTATION(#25,'Body','Tessellation',(#{fs}));\n#{pds}=IFCPRODUCTDEFINITIONSHAPE($,$,(#{rep}));").unwrap();
        let lp = self.placement(Some(101), V3::ZERO, 0.0);
        self.void(pds, lp);
        self
    }

    fn model(&self) -> Model {
        Model::from_bytes(format!("{}ENDSEC;\nEND-ISO-10303-21;\n", self.text).into_bytes()).unwrap()
    }
}

fn shape(m: &Model, openings: bool) -> Option<Shape> {
    let k = Kernel::new(m, Settings { openings, ..Settings::default() });
    k.shape(100).unwrap()
}

/// Merged mesh of the host in its object coordinates.
fn host_mesh(m: &Model) -> Mesh {
    let mut out = Mesh::default();
    if let Some(s) = shape(m, true) {
        s.parts.iter().for_each(|p| out.append(&p.mesh));
    }
    out
}

/// The BSP reference: `host` minus each box, then repaired.
fn bsp(host: V3, boxes: &[(V3, V3)]) -> Mesh {
    let mut m = Mesh::cuboid(V3::ZERO, host);
    for &(a, b) in boxes {
        m = boolean(&m, &Mesh::cuboid(a, b), BooleanOp::Difference);
    }
    repair(&mut m);
    m
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-6 * b.abs().max(1.0)
}

/// Host box `d` with `boxes` cut out, built through the kernel: checks a
/// closed result of volume `vol` (also the BSP volume), returns the mesh.
fn check(ifc: Ifc, d: V3, boxes: &[(V3, V3)], vol: f64) -> Mesh {
    let m = host_mesh(&ifc.model());
    let reference = bsp(d, boxes);
    assert!(close(reference.volume(), vol), "bsp volume {} vs {vol}", reference.volume());
    if vol == 0.0 {
        assert!(m.is_empty(), "{} triangles left", m.tri.len());
        return m;
    }
    assert!(m.is_closed(), "not closed");
    assert!(close(m.volume(), vol), "volume {} vs {vol}", m.volume());
    // no more triangles than the BSP leaves
    assert!(m.tri.len() <= reference.tri.len(), "{} vs bsp {}", m.tri.len(), reference.tri.len());
    m
}

const WALL: V3 = v3(5000., 200., 3000.);

fn wall() -> Ifc {
    Ifc::new().host("IFCWALL", WALL, v3(1000., 2000., 0.), 0.0)
}

#[test]
fn window() {
    let b = [(v3(1000., -100., 900.), v3(2000., 300., 2100.))];
    let m = check(wall().opening(b[0].0, b[0].1), WALL, &b, 5000. * 200. * 3000. - 1000. * 200. * 1200.);
    assert_eq!(m.tri.len(), 32);
}

#[test]
fn door_and_window() {
    let b = [(v3(800., -100., 0.), v3(1700., 300., 2100.)), (v3(3000., -100., 900.), v3(3900., 300., 2100.))];
    let m = check(wall().opening(b[0].0, b[0].1).opening(b[1].0, b[1].1), WALL, &b, 3e9 - 200. * (900. * 2100. + 900. * 1200.));
    assert_eq!(m.tri.len(), 48);
}

#[test]
fn door_flush_with_the_wall_faces() {
    // exactly as thick as the wall, from below the floor
    let b = [(v3(800., 0., -50.), v3(1700., 200., 2100.))];
    let m = check(wall().opening(b[0].0, b[0].1), WALL, &b, 3e9 - 200. * 900. * 2100.);
    assert_eq!(m.tri.len(), 28);
}

#[test]
fn corner_opening() {
    let b = [(v3(4000., -100., 2000.), v3(5500., 300., 3500.))];
    check(wall().opening(b[0].0, b[0].1), WALL, &b, 3e9 - 200. * 1000. * 1000.);
}

#[test]
fn overlapping_openings() {
    let b = [(v3(1000., -100., 1000.), v3(2000., 300., 2000.)), (v3(1500., -100., 1500.), v3(2500., 300., 2500.))];
    check(wall().opening(b[0].0, b[0].1).opening(b[1].0, b[1].1), WALL, &b, 3e9 - 200. * 1.75e6);
}

#[test]
fn opening_splits_the_wall() {
    let b = [(v3(2000., -100., -100.), v3(3000., 300., 3100.))];
    let m = check(wall().opening(b[0].0, b[0].1), WALL, &b, 3e9 - 200. * 1000. * 3000.);
    assert_eq!(m.tri.len(), 24);
}

#[test]
fn opening_covering_the_wall() {
    let b = [(v3(-100., -100., -100.), v3(5100., 300., 3100.))];
    let ifc = wall().opening(b[0].0, b[0].1);
    check(ifc.clone(), WALL, &b, 0.0);
    assert!(shape(&ifc.model(), true).is_none());
}

#[test]
fn slab_with_a_shaft() {
    let d = v3(6000., 4000., 250.);
    let b = [(v3(1000., 1000., -50.), v3(2000., 2500., 300.))];
    let ifc = Ifc::new().host("IFCSLAB", d, v3(0., 0., 3000.), 0.0).opening(b[0].0, b[0].1);
    let m = check(ifc, d, &b, 6000. * 4000. * 250. - 1000. * 1500. * 250.);
    assert_eq!(m.tri.len(), 32);
}

#[test]
fn opening_not_reaching_the_wall() {
    let ifc = wall().opening(v3(6000., -100., 0.), v3(7000., 300., 2000.));
    let s = shape(&ifc.model(), true).unwrap();
    assert!(s.warnings.is_empty(), "{:?}", s.warnings);
    assert_eq!(s.triangle_count(), 12);
    assert!(close(host_mesh(&ifc.model()).volume(), 3e9));
}

#[test]
fn rotated_wall() {
    // host rotated in the world; openings placed relative to it stay
    // axis-aligned in the host's coordinates
    let b = [(v3(800., -100., 0.), v3(1700., 300., 2100.)), (v3(3000., -100., 900.), v3(3900., 300., 2100.))];
    let ifc = Ifc::new().host("IFCWALL", WALL, v3(12345.6, -789., 100.), 0.7).opening(b[0].0, b[0].1).opening(b[1].0, b[1].1);
    let m = check(ifc, WALL, &b, 3e9 - 200. * (900. * 2100. + 900. * 1200.));
    assert_eq!(m.tri.len(), 48);
}

#[test]
fn niche_falls_back_to_the_bsp() {
    // not through the wall: exactly what the BSP boolean gives
    let (lo, hi) = (v3(1000., 100., 1000.), v3(2000., 300., 2000.));
    let ifc = wall().opening(lo, hi);
    let m = ifc.model();
    let got = host_mesh(&m);
    assert!(got.is_closed());
    assert!(close(got.volume(), 3e9 - 1000. * 100. * 1000.));
    // the kernel's own steps: host welded at the part weld tolerance
    // (0.01 mm), cutter moved into host coordinates, welded, one boolean
    let weld = 1e-2;
    let mut host = shape(&m, false).unwrap().parts[0].mesh.clone();
    host.weld(weld);
    let k = Kernel::new(&m, Settings::default());
    let mut cutter = k.item_mesh(ifc.solid).unwrap().transformed(&Transform::translate(lo));
    cutter.weld(weld);
    cutter.orient_outward();
    let mut want = boolean(&host, &cutter, BooleanOp::Difference);
    repair(&mut want);
    assert_eq!(got, want);
}

#[test]
fn open_cutter_is_skipped_with_a_warning() {
    let b = [(v3(1000., -100., 900.), v3(2000., 300., 2100.))];
    let ifc = wall().opening(b[0].0, b[0].1).open_opening();
    let s = shape(&ifc.model(), true).unwrap();
    assert_eq!(s.warnings.len(), 1, "{:?}", s.warnings);
    assert!(s.warnings[0].ends_with("is not a closed solid; skipped"), "{:?}", s.warnings);
    check(ifc, WALL, &b, 3e9 - 1000. * 200. * 1200.);
}
