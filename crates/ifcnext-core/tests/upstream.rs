//! Regression tests for geometry bugs reported against upstream
//! IfcOpenShell. Each fixture in `tests/fixtures/upstream/` is a minimal
//! reproduction of one issue; `docs/UPSTREAM_FIXES.md` maps issues to tests.

use ifcnext_core::geom::{Kernel, Settings};
use ifcnext_core::math::{v3, V3};
use ifcnext_core::mesh::Mesh;
use ifcnext_core::Model;
use std::f64::consts::PI;

fn load(name: &str) -> Model {
    Model::open(format!("{}/tests/fixtures/upstream/{name}.ifc", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn kernel(m: &Model) -> Kernel<'_> {
    Kernel::new(m, Settings { segments: 256, ..Settings::default() })
}

/// Mesh of one representation item, welded so that closedness can be checked.
fn item(k: &Kernel, id: u64) -> Mesh {
    let mut m = k.item_mesh(id).unwrap_or_else(|e| panic!("#{id}: {e:?}"));
    m.weld(1e-7);
    m
}

fn assert_close(got: f64, want: f64, rel: f64, what: &str) {
    assert!((got - want).abs() <= rel * want.abs().max(1e-12), "{what}: got {got}, want {want}");
}

fn assert_solid(m: &Mesh, what: &str) {
    assert!(!m.is_empty(), "{what}: empty mesh");
    assert!(m.is_closed(), "{what}: mesh is not watertight");
    assert!(m.volume() > 0.0, "{what}: inward-facing (volume {})", m.volume());
}

fn bbox(m: &Mesh) -> (V3, V3) {
    m.bbox().expect("non-empty mesh")
}

fn near(a: V3, b: V3, tol: f64) -> bool {
    (a - b).len() <= tol
}

// --------------------------------------------------------------- swept disks

#[test]
fn swept_disk_along_closed_directrix() {
    let m = load("swept_disk_closed_directrix");
    let k = kernel(&m);
    let torus = item(&k, 101);
    assert_solid(&torus, "torus");
    // Pappus: 2π R · π r²
    assert_close(torus.volume(), 2.0 * PI * 1.0 * PI * 0.01, 5e-4, "torus volume");
    let ring = item(&k, 115);
    assert_solid(&ring, "square ring");
    // mitred corners: cross-section area × centre-line length
    assert_close(ring.volume(), PI * 0.01 * 8.0, 5e-4, "square ring volume");
}

// --------------------------------------------------------------- curves

/// Bounding box of a thin (r = 1 mm) swept disk: the curve's box within 2r.
fn curve_box(k: &Kernel, id: u64) -> (V3, V3) {
    bbox(&item(k, id))
}

#[test]
fn trimmed_circle_against_sense() {
    let m = load("trimmed_curves");
    let k = kernel(&m);
    // 0..90° with SenseAgreement .F. is the 270° arc through (-1,0) and (0,-1)
    for id in [201, 204] {
        let (lo, hi) = curve_box(&k, id);
        assert!(near(lo, v3(-1., -1., 0.), 2e-3) && near(hi, v3(1., 1., 0.), 2e-3), "#{id}: {lo:?} {hi:?}");
        assert_close(item(&k, id).volume(), PI * 1e-6 * 1.5 * PI, 2e-3, "270° arc length");
    }
}

#[test]
fn trimmed_bspline_by_parameter() {
    let m = load("trimmed_curves");
    let k = kernel(&m);
    // C(0.5) = (1, 1), C(1) = (2, 0)
    let (lo, hi) = curve_box(&k, 214);
    assert!(near(lo, v3(1., 0., 0.), 2e-3) && near(hi, v3(2., 1., 0.), 2e-3), "{lo:?} {hi:?}");
}

#[test]
fn trimmed_line_uses_vector_magnitude() {
    let m = load("trimmed_curves");
    let k = kernel(&m);
    let (lo, hi) = curve_box(&k, 223);
    assert!(near(lo, v3(3., -1e-3, -1e-3), 1e-6) && near(hi, v3(6., 1e-3, 1e-3), 1e-6), "{lo:?} {hi:?}");
}

#[test]
fn composite_curve_segment_same_sense() {
    let m = load("composite_curve_sense");
    let k = kernel(&m);
    for id in [109, 116] {
        let d = item(&k, id);
        assert_solid(&d, "D profile");
        assert_close(d.volume(), PI / 2.0, 1e-3, "D area × 1");
    }
}

fn product_volume(m: &Model, id: u64) -> (f64, Mesh) {
    let k = kernel(m);
    let s = k.shape(id).unwrap().unwrap_or_else(|| panic!("#{id} has no shape"));
    let mut w = s.world_mesh(k.length_unit);
    w.weld(1e-7);
    (w.volume(), w)
}

#[test]
fn swept_disk_reversed_arc_start() {
    // IfcOpenShell #10387
    let m = load("swept_disk");
    let k = kernel(&m);
    let annulus = PI * (0.05f64.powi(2) - 0.03f64.powi(2));
    let arc = item(&k, 103);
    assert_solid(&arc, "reversed trimmed arc");
    assert_close(arc.volume(), annulus * PI / 2.0, 2e-3, "arc sweep");
    let arc_line = item(&k, 110);
    assert_solid(&arc_line, "reversed arc + line");
    assert_close(arc_line.volume(), annulus * (PI / 2.0 + 1.0), 2e-3, "arc + line sweep");
    // the volume must not depend on where the solid is
    let moved = arc_line.clone().transformed(&ifcnext_core::math::Transform::translate(v3(100., -50., 7.)));
    assert_close(moved.volume(), arc_line.volume(), 1e-6, "translated volume");
}

#[test]
fn swept_disk_volume_independent_of_direction() {
    // IfcOpenShell #9571
    let m = load("swept_disk");
    let k = kernel(&m);
    let want = PI * 0.008f64.powi(2);
    for id in [124, 125] {
        let b = item(&k, id);
        assert_solid(&b, "bar");
        assert_close(b.volume(), want, 1e-3, "bar volume");
    }
}

#[test]
fn swept_disk_on_indexed_poly_curve_with_arc() {
    // IfcOpenShell #8106, #9511
    let m = load("swept_disk");
    let k = kernel(&m);
    let b = item(&k, 132);
    assert_solid(&b, "pipe bend");
    assert_close(b.volume(), PI * 0.0025 * (2.0 + PI / 2.0), 2e-3, "pipe bend volume");
    let (lo, hi) = bbox(&b);
    assert!(near(lo, v3(-0.05, -0.05, 0.), 1e-6) && near(hi, v3(2., 0.05, 2.05), 1e-3), "{lo:?} {hi:?}");
}

#[test]
fn swept_disk_polygonal_fillet_radius() {
    // IfcOpenShell #4094, #2322
    let m = load("swept_disk");
    let k = kernel(&m);
    let b = item(&k, 144);
    assert_solid(&b, "filleted bar");
    // centre line: two straight legs shortened by the fillet plus a quarter circle
    let len = 4.0 - 2.0 * 0.5 + PI / 2.0 * 0.5;
    assert_close(b.volume(), PI * 0.01 * len, 2e-3, "filleted bar volume");
}

#[test]
fn swept_disk_opening_is_a_solid_subtraction() {
    // IfcOpenShell #9256
    let m = load("swept_disk_opening");
    let (v, w) = product_volume(&m, 100);
    assert!(w.is_closed(), "bar with opening is watertight");
    assert_close(v, PI * 0.016f64.powi(2) * (2.7 - 1.4), 2e-3, "bar volume after opening");
    let (lo, hi) = bbox(&w);
    assert!(lo.z.abs() < 1e-9 && (hi.z - 2.7).abs() < 1e-9, "both remaining pieces kept: {lo:?} {hi:?}");
}

// --------------------------------------------------------------- profiles

/// Area ratio of a regular n-gon to its circumscribed circle.
fn ngon(n: f64) -> f64 {
    n / (2.0 * PI) * (2.0 * PI / n).sin()
}

#[test]
fn profile_with_several_voids() {
    // IfcOpenShell #5267
    let m = load("profiles");
    let k = kernel(&m);
    let s = item(&k, 114);
    assert_solid(&s, "slab with two voids");
    assert_close(s.volume(), 16.0 - 1.0 - PI * 0.25 * ngon(256.0), 1e-9, "slab volume");
}

#[test]
fn tapered_extrusion_keeps_voids() {
    // IfcOpenShell #1348, #5891
    let m = load("profiles");
    let k = kernel(&m);
    // cross-section area grows as (1+t)^2: ∫ A0 (1+t)^2 dt = A0 * 7/3
    let s = item(&k, 134);
    assert_solid(&s, "tapered with void");
    assert_close(s.volume(), 3.0 * 7.0 / 3.0, 1e-9, "tapered void volume");
    let p = item(&k, 142);
    assert_solid(&p, "tapered hollow circle");
    assert_close(p.volume(), PI * (0.25 - 0.16) * ngon(256.0) * 7.0 / 3.0, 1e-6, "tapered pipe volume");
}

#[test]
fn thin_walled_circle_hollow_profile() {
    // IfcOpenShell #567
    let m = load("profiles");
    let k = kernel(&m);
    let s = item(&k, 151);
    assert_solid(&s, "thin pipe");
    assert_close(s.volume(), PI * (0.125f64.powi(2) - 0.123f64.powi(2)) * ngon(256.0), 1e-6, "thin pipe volume");
}

#[test]
fn center_line_profile_thickness() {
    // IfcOpenShell #10336
    let m = load("profiles");
    let k = kernel(&m);
    let s = item(&k, 165);
    assert_solid(&s, "centre-line profile");
    assert_close(s.volume(), 0.1 * 3.0, 1e-9, "centre-line band volume");
}

#[test]
fn i_shape_fillets_and_flange_edges() {
    // IfcOpenShell #9744, #2631
    let m = load("profiles");
    let k = kernel(&m);
    let base = 2.0 * 0.2 * 0.013 + (0.4 - 2.0 * 0.013) * 0.008;
    let fillet = (4.0 - PI) * 0.016f64.powi(2);
    let s = item(&k, 171);
    assert_solid(&s, "I fillets");
    assert_close(s.volume(), base + fillet, 1e-4, "I with root fillets");
    let e = item(&k, 173);
    assert_solid(&e, "I flange edges");
    assert_close(e.volume(), base + fillet - (4.0 - PI) * 0.005f64.powi(2), 1e-4, "I with flange edge radius");
}

#[test]
fn rounded_rectangle_area() {
    // IfcOpenShell #9768
    let m = load("profiles");
    let k = kernel(&m);
    let s = item(&k, 181);
    assert_close(s.volume(), 2.0 - (4.0 - PI) * 0.04, 1e-4, "rounded rectangle");
}

#[test]
fn derived_profile_rotated_once() {
    // IfcOpenShell #10043
    let m = load("profiles");
    let k = kernel(&m);
    let (lo, hi) = bbox(&item(&k, 194));
    let (c, s) = ((PI / 6.0).cos(), (PI / 6.0).sin());
    let hx = c * 1.0 + s * 0.25;
    let hy = s * 1.0 + c * 0.25;
    assert!(near(lo, v3(-hx, -hy, 0.), 1e-9) && near(hi, v3(hx, hy, 1.), 1e-9), "{lo:?} {hi:?}");
}

#[test]
fn indexed_poly_curve_arc_bulges_through_mid_point() {
    // IfcOpenShell #4960
    let m = load("profiles");
    let k = kernel(&m);
    let s = item(&k, 203);
    assert_solid(&s, "half disk");
    assert_close(s.volume(), PI / 2.0, 1e-3, "half disk area");
    let (lo, hi) = bbox(&s);
    assert!(near(lo, v3(0., -1., 0.), 1e-9) && near(hi, v3(2., 0., 1.), 1e-9), "{lo:?} {hi:?}");
}


// --------------------------------------------------------------- mapped items

#[test]
fn mapped_item_non_uniform_scale() {
    // IfcOpenShell #6841
    let m = load("mapped_nonuniform");
    let k = kernel(&m);
    let a = item(&k, 107);
    assert_solid(&a, "non-uniform");
    assert_close(a.volume(), 3.75, 1e-9, "scaled block volume");
    let (lo, hi) = bbox(&a);
    assert!(near(lo, V3::ZERO, 1e-9) && near(hi, v3(5., 0.5, 1.5), 1e-9), "{lo:?} {hi:?}");
    // Axis1 = +y: local x (scale 5) along world y, local y = z × x = -x (scale 0.5)
    let b = item(&k, 111);
    assert_solid(&b, "rotated non-uniform");
    let (lo, hi) = bbox(&b);
    assert!(near(lo, v3(-0.5, 0., 0.), 1e-9) && near(hi, v3(0., 5., 1.5), 1e-9), "{lo:?} {hi:?}");
    // a negative scale mirrors without turning the solid inside out
    let c = item(&k, 121);
    assert_solid(&c, "mirrored");
    assert_close(c.volume(), 2.0, 1e-9, "mirrored volume");
    let (lo, hi) = bbox(&c);
    assert!(near(lo, v3(0., -2., 0.), 1e-9) && near(hi, v3(1., 0., 1.), 1e-9), "{lo:?} {hi:?}");
}

// --------------------------------------------------------------- half spaces

#[test]
fn half_space_normal_and_agreement_flag() {
    // IfcOpenShell #9767
    let m = load("halfspaces");
    let k = kernel(&m);
    for (id, want, what) in [
        (111, 2.4, "normal down, .T."),
        (113, 2.4, "normal up, .F."),
        (115, 0.4, "normal up, .T."),
        (117, 0.4, "normal down, .F."),
        (124, 4.0 * 0.2 * 2.8, "vertical plane"),
    ] {
        let s = item(&k, id);
        assert_solid(&s, what);
        assert_close(s.volume(), want, 1e-9, what);
    }
    let (lo, hi) = bbox(&item(&k, 115));
    assert!((lo.z - 2.4).abs() < 1e-9 && (hi.z - 2.8).abs() < 1e-9, "kept the top: {lo:?} {hi:?}");
}

#[test]
fn polygonal_bounded_half_space_is_bounded() {
    // IfcOpenShell #9767 (last point), #616, #1015
    let m = load("halfspaces");
    let k = kernel(&m);
    let s = item(&k, 136);
    assert_solid(&s, "polygonal bounded");
    assert_close(s.volume(), 2.8 - 2.0 * 0.2 * 0.4, 1e-9, "only x < 2 clipped");
}

#[test]
fn half_space_on_thin_sheet_leaves_no_spikes() {
    // IfcOpenShell #10073
    let m = load("halfspaces");
    let k = kernel(&m);
    let s = item(&k, 146);
    assert_solid(&s, "clipped sheet");
    let (lo, hi) = bbox(&s);
    assert!(lo.z.abs() < 1e-12 && (hi.z - 0.001).abs() < 1e-12, "z extent {lo:?} {hi:?}");
    assert!(lo.x.abs() < 1e-12 && (hi.x - 1.0).abs() < 1e-6 && hi.y <= 1.0 + 1e-12, "{lo:?} {hi:?}");
    assert_close(s.volume(), 0.001 - 0.5 * 0.1 * 0.001f64.powi(2), 1e-6, "sheet volume");
}

#[test]
fn hole_tangent_to_end_cut_keeps_both() {
    // IfcOpenShell #10407
    let m = load("halfspaces");
    let k = kernel(&m);
    let s = item(&k, 160);
    assert_solid(&s, "plate");
    let want = (0.2 - 0.045) * 0.1 * 0.01 - PI * 0.03f64.powi(2) * ngon(256.0) * 0.01;
    assert_close(s.volume(), want, 1e-6, "plate with hole and end cut");
    let (lo, _) = bbox(&s);
    assert!((lo.x - 0.045).abs() < 1e-12, "end cut applied: {lo:?}");
}

// --------------------------------------------------------------- openings

#[test]
fn opening_with_degenerate_profile_point() {
    // IfcOpenShell #10024
    let m = load("openings");
    let (v, w) = product_volume(&m, 100);
    assert!(w.is_closed());
    assert_close(v, 3.6 - 0.3, 1e-9, "wall with opening");
}

#[test]
fn opening_with_self_touching_outline() {
    // IfcOpenShell #6287
    let m = load("openings");
    let (v, w) = product_volume(&m, 300);
    assert!(w.is_closed());
    assert_close(v, 3.6 - 2.0 * 0.5 * 0.3, 1e-9, "wall with two bridged cut-outs");
}

#[test]
fn opening_in_open_surface_trims_it() {
    // IfcOpenShell #10076
    let m = load("openings");
    let k = kernel(&m);
    let s = k.shape(500).unwrap().unwrap();
    let w = s.world_mesh(1.0);
    let (lo, hi) = bbox(&w);
    assert!(lo.z.abs() < 1e-12 && hi.z.abs() < 1e-12, "no faces of the opening body added: {lo:?} {hi:?}");
    assert_close(w.area(), 100.0 - 4.0, 1e-9, "terrain area with the cut removed");
}

// --------------------------------------------------------------- face sets

#[test]
fn triangulated_face_set_pn_index() {
    // IfcOpenShell #3434
    let m = load("facesets");
    let k = kernel(&m);
    let c = item(&k, 101);
    assert_solid(&c, "PnIndex cube");
    assert_close(c.volume(), 1.0, 1e-12, "cube volume");
    let (lo, hi) = bbox(&c);
    assert!(near(lo, V3::ZERO, 0.0) && near(hi, v3(1., 1., 1.), 0.0), "{lo:?} {hi:?}");
}

#[test]
fn inconsistently_wound_face_sets_are_reoriented() {
    // IfcOpenShell #10296
    let m = load("facesets");
    let k = kernel(&m);
    for id in [117, 120] {
        let c = item(&k, id);
        assert_solid(&c, "cube with one reversed face");
        assert_close(c.volume(), 1.0, 1e-12, "cube volume");
    }
}

#[test]
fn polygonal_face_with_voids() {
    let m = load("facesets");
    let k = kernel(&m);
    let c = item(&k, 141);
    assert_solid(&c, "slab with hole");
    assert_close(c.volume(), 3.0, 1e-12, "slab volume");
}

// --------------------------------------------------------------- advanced breps

#[test]
fn advanced_brep_cylindrical_hole() {
    // IfcOpenShell #9570
    let m = load("advanced_brep_hole");
    let k = kernel(&m);
    let s = item(&k, 171);
    assert_solid(&s, "box with hole");
    assert_close(s.volume(), 0.48 - PI * 0.0225 * ngon(256.0) * 0.6, 1e-6, "box minus hole");
}

// --------------------------------------------------------------- revolutions

#[test]
fn revolved_circle_is_a_sphere() {
    // IfcOpenShell #1030
    let m = load("revolved");
    let k = kernel(&m);
    let s = item(&k, 103);
    assert_solid(&s, "sphere");
    assert_close(s.volume(), 4.0 / 3.0 * PI, 2e-3, "sphere volume");
}

#[test]
fn revolved_tapered_uses_end_profile() {
    // IfcOpenShell #3540
    let m = load("revolved");
    let k = kernel(&m);
    let s = item(&k, 120);
    assert_solid(&s, "tapered revolution");
    // ∫ w (1 + w/2) dθ with w = 1 + θ/(π/2)
    assert_close(s.volume(), 4.0 * PI / 3.0, 1e-3, "tapered revolution volume");
}

#[test]
fn plane_angle_unit_degrees() {
    // IfcOpenShell #10183, #498
    let m = load("revolved_degrees");
    let k = kernel(&m);
    assert_close(k.angle_unit, PI / 180.0, 1e-12, "degree unit");
    let s = item(&k, 105);
    assert_solid(&s, "90° revolution");
    assert_close(s.volume(), PI / 2.0 * 1.5, 1e-3, "quarter ring volume");
}

#[test]
fn trimmed_curve_of_trimmed_curve() {
    // IfcOpenShell #498
    let m = load("revolved_degrees");
    let k = kernel(&m);
    let (lo, hi) = bbox(&item(&k, 113));
    let c = (PI / 4.0).cos();
    assert!(near(lo, v3(-c, c, 0.), 2e-3) && near(hi, v3(c, 1., 0.), 2e-3), "{lo:?} {hi:?}");
}

// --------------------------------------------------------------- sweeps

#[test]
fn surface_curve_swept_area_is_mitred() {
    // IfcOpenShell #1541
    let m = load("sweeps");
    let k = kernel(&m);
    let s = item(&k, 106);
    assert_solid(&s, "surface curve sweep");
    assert_close(s.volume(), 0.04 * 4.0, 1e-9, "mitred L volume");
}

#[test]
fn fixed_reference_swept_area() {
    // IfcOpenShell #2598
    let m = load("sweeps");
    let k = kernel(&m);
    let s = item(&k, 113);
    assert_solid(&s, "fixed reference sweep");
    assert_close(s.volume(), 0.04 * 3.0, 1e-9, "straight sweep volume");
    let (lo, hi) = bbox(&s);
    assert!(near(lo, v3(0., -0.1, -0.1), 1e-9) && near(hi, v3(3., 0.1, 0.1), 1e-9), "{lo:?} {hi:?}");
}

// --------------------------------------------------------------- units, determinism

#[test]
fn project_library_does_not_hide_project_units() {
    // IfcOpenShell #9294
    let m = load("units_project_library");
    let k = kernel(&m);
    assert_close(k.length_unit, 1e-3, 1e-12, "millimetres");
}

#[test]
fn shared_reversed_curves_are_deterministic() {
    // IfcOpenShell #8050: a curve reused through SameSense .F. must not be mutated
    let m = load("swept_disk");
    let k = kernel(&m);
    let first: Vec<Mesh> = [103, 110].iter().map(|&i| item(&k, i)).collect();
    let k = &k;
    for _ in 0..8 {
        let again: Vec<Mesh> = std::thread::scope(|s| {
            let hs: Vec<_> = [110, 103].iter().map(|&i| s.spawn(move || item(k, i))).collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert!(again[0] == first[1] && again[1] == first[0]);
    }
}
