//! Cases from the IfcOpenShell issue tracker, tried on ifcnext on 2026-12-25.
//!
//! Each fixture in `tests/fixtures/ifcopenshell/` is written by hand and starts
//! with the number of its issue. Expected values are worked out by hand.
//! `upstream.rs` holds the cases of an earlier study.
//!
//! A test with `#[ignore = "known bug: ..."]` describes the right result and
//! fails today. Remove the line in the change that fixes the bug. To see them:
//!
//! ```text
//! cargo test -p ifcnext-core --test ifcopenshell_issues -- --ignored
//! ```

use ifcnext_core::geom::{Kernel, Settings};
use ifcnext_core::mesh::Mesh;
use ifcnext_core::Model;
use std::f64::consts::PI;

fn load(name: &str) -> Model {
    Model::open(format!("{}/tests/fixtures/ifcopenshell/{name}.ifc", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn settings() -> Settings {
    Settings { segments: 256, ..Settings::default() }
}

/// The shape of product `id` in metres, sewn, and its warnings.
fn product(name: &str, id: u64) -> Result<(Mesh, Vec<String>), String> {
    let m = load(name);
    let k = Kernel::new(&m, settings());
    let s = k.shape(id).map_err(|e| e.to_string())?.ok_or("no shape")?;
    let mut w = s.world_mesh(k.length_unit);
    // volumes far from the origin lose digits: measure at the middle
    let (lo, hi) = w.bbox().ok_or("empty mesh")?;
    let middle = (lo + hi) * 0.5;
    w.pos.iter_mut().for_each(|p| *p = *p - middle);
    w.weld(1e-6);
    Ok((w, s.warnings))
}

/// The products that a conversion of the model would draw.
fn products(name: &str) -> Vec<u64> {
    Kernel::new(&load(name), settings()).products()
}

fn mesh(name: &str) -> Mesh {
    product(name, 60).unwrap_or_else(|e| panic!("{name}: {e}")).0
}

fn close(got: f64, want: f64, rel: f64, what: &str) {
    assert!((got - want).abs() <= rel * want.abs(), "{what}: got {got}, want {want}");
}

/// Product #60 of `name` is a closed solid of this volume and area.
fn solid(name: &str, volume: f64, area: f64) {
    let m = mesh(name);
    close(m.volume(), volume, 3e-3, "volume");
    close(m.area(), area, 3e-3, "area");
    assert!(m.is_closed(), "{name}: not closed");
}

/// Product #60 of `name` has a surface of this area.
fn surface(name: &str, area: f64) {
    close(mesh(name).area(), area, 3e-3, "area");
}

/// Product #60 of `name` cannot be built, and the error says why.
fn refused(name: &str, why: &str) {
    let e = product(name, 60).expect_err("a shape");
    assert!(e.contains(why), "{name}: {e}");
}

fn size(m: &Mesh) -> [f64; 3] {
    let (lo, hi) = m.bbox().unwrap();
    [hi.x - lo.x, hi.y - lo.y, hi.z - lo.z]
}

/// One test for each `name => check` line.
macro_rules! cases {
    ($($(#[$attr:meta])* $name:ident => $check:expr;)*) => {
        $($(#[$attr])* #[test] fn $name() { $check })*
    };
}

// ------------------------------------------------- right today: keep it so

cases! {
    // placements and units
    issue_10240_axis_of_1e_170 => solid("10240_tiny_axis", 1.0, 6.0);
    issue_9445_5113_placement_without_axes => solid("9445_null_placement", 1.0, 6.0);
    issue_8074_decimetre => solid("8074_decimetre", 1e-3, 0.06);
    issue_9926_library_without_units => solid("9926_library_without_units", 1e-9, 6e-6);
    issue_9770_volume_far_from_origin => solid("9770_far_from_origin", 2.8, 31.12);

    // which representation is used
    issue_9771_2744_axis_before_body => solid("9771_axis_before_body", 1.0, 6.0);
    issue_10510_reference_of_an_opening_is_not_cut => solid("10510_opening_reference", 1.0, 6.0);
    issue_973_opening_without_shape => solid("973_opening_without_shape", 1.0, 6.0);

    // openings
    issue_9762_9748_openings_side_by_side => solid("9762_openings_side_by_side", 2.4, 27.52);
    issue_9762_9748_openings_overlap => solid("9762_openings_overlap", 2.54, 28.92);

    // profiles and curves
    issue_10498_gap_in_composite_curve => solid("10498_composite_curve_gap", 1.0 + PI / 8.0, 2.0 * (1.0 + PI / 8.0) + 3.0 + PI / 2.0);
    issue_1367_asymmetric_i_shape_ifc4 => solid("1367_asymmetric_i_shape", 0.43, 9.66);
    issue_1295_polyline_of_one_point => refused("1295_one_point_polyline", "#72");

    // breps and tessellations
    issue_10249_faceted_brep_with_voids => solid("10249_faceted_brep_with_voids", 63.0, 102.0);
    issue_10249_advanced_brep_with_voids => solid("10249_advanced_brep_with_voids", 63.0, 102.0);
    issue_7724_polygonal_face_set => solid("7724_polygonal_face_set", 1.0, 6.0);
    issue_6742_csg_cylinder => solid("6742_csg_cylinder", PI / 2.0, 2.5 * PI);

    // surfaces
    issue_10632_curve_bounded_plane_with_hole => surface("10632_curve_bounded_plane_hole", 11.0);
    issue_8013_surface_of_linear_extrusion => surface("8013_linear_extrusion_surface", 20.0);

    // sweeps along an alignment
    issue_7674_sectioned_solid => solid("7674_sectioned_solid", 10.0, 42.0);
    issue_7674_sectioned_solid_part_of_directrix => solid("7674_sectioned_solid_part", 6.0, 26.0);
    issue_6386_section_turned_by_ref_direction => solid("6386_skewed_section", 8.535_534, 39.073_215);
    issue_9820_7658_sectioned_solid_that_widens => solid("9820_sectioned_taper", 70.0 / 3.0, 65.074_953);
    issue_7338_7621_open_cross_profile => surface("7338_open_cross_profile", 60.0);

    // what refers to itself is refused, not followed for ever
    issue_10565_boolean_of_itself => refused("10565_circular_boolean", "nesting too deep");
    issue_10565_mapped_item_of_itself => refused("10565_circular_mapped_item", "cyclic");

    // odd attribute values
    issue_9860_name_with_a_type => solid("9860_typed_name", 1.0, 6.0);
    issue_9600_blank_guid_of_a_quantity_set => solid("9600_blank_guid_quantity", 1.0, 6.0);
}

#[test]
fn issue_6273_circular_placement() {
    let (m, warnings) = product("6273_circular_placement", 60).unwrap();
    close(m.volume(), 1.0, 1e-9, "volume");
    assert!(warnings.iter().any(|w| w.contains("relative to itself")), "{warnings:?}");
}

#[test]
fn issue_10386_products_after_a_grid_placement() {
    for id in [60, 61, 62] {
        close(product("10386_grid_placement", id).unwrap().0.volume(), 1.0, 1e-9, "volume");
    }
}

#[test]
fn issue_9348_10049_opening_on_a_mapped_body() {
    close(product("9348_opening_on_mapped_body", 60).unwrap().0.volume(), 0.75, 1e-9, "wall with the opening");
    close(product("9348_opening_on_mapped_body", 61).unwrap().0.volume(), 1.0, 1e-9, "wall that shares its body");
}

#[test]
fn issue_10595_products_that_share_a_guid_are_both_drawn() {
    assert_eq!(products("10595_duplicate_guid"), [60, 61]);
}

/// A cable of 2001 points: the tube is as thick all the way.
#[test]
fn issue_10629_dense_cable() {
    let m = mesh("10629_dense_cable");
    // length of the points of the fixture
    let l = 50.212_589;
    close(m.volume(), PI * 0.02 * 0.02 * l, 3e-3, "volume");
    assert!(m.is_closed());
}

/// Legs of 2 mm and a radius of 10 mm: it ends, and stays near its directrix.
#[test]
fn issue_8400_legs_shorter_than_the_radius() {
    let m = mesh("8400_short_directrix_legs");
    let [x, y, z] = size(&m);
    // 300 legs on a helix of radius 17 mm that climbs 0.5 mm a leg
    assert!(x < 0.06 && y < 0.06 && z < 0.18, "{x} {y} {z}");
}

#[test]
fn issue_10552_end_of_a_clothoid() {
    let m = load("10552_clothoid");
    let k = Kernel::new(&m, settings());
    let w = k.shape(60).unwrap().unwrap().world_mesh(k.length_unit);
    let (_, hi) = w.bbox().unwrap();
    // the end of the curve (from a fine integral) and the disk of 1 mm across it
    let (x, y, turn) = (62.418_412, 10.477_699, 0.5f64);
    assert!((hi.x - (x + 1e-3 * turn.sin())).abs() < 2e-6, "{}", hi.x);
    assert!((hi.y - (y + 1e-3 * turn.cos())).abs() < 2e-6, "{}", hi.y);
}

/// Damaged files (#5679, #5683, #6032, #6750): an error or a model, never a panic.
#[test]
fn issue_6750_damaged_files() {
    let dir = format!("{}/tests/fixtures/ifcopenshell", env!("CARGO_MANIFEST_DIR"));
    let mut names: Vec<_> = std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()).filter(|p| p.metadata().unwrap().len() < 5000).collect();
    names.sort();
    // xorshift: the same damage in every run
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = |n: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x % n as u64) as usize
    };
    let junk: [&[u8]; 14] = [b"(", b")", b"'", b";", b"#", b"$", b"*", b",", b"/*", b"#+29", b"1E999", b"#99999999999999999999", b"\\X2\\", b"\xff"];
    for path in &names {
        let whole = std::fs::read(path).unwrap();
        for _ in 0..8 {
            let mut b = whole.clone();
            for _ in 0..=next(6) {
                let i = next(b.len());
                match next(3) {
                    0 => {
                        let end = (i + 1 + next(20)).min(b.len() - 1);
                        b.drain(i.min(end)..end);
                    }
                    1 => drop(b.splice(i..i, junk[next(junk.len())].iter().copied())),
                    _ => b[i] = next(256) as u8,
                }
            }
            if let Ok(m) = Model::from_bytes(b) {
                Kernel::new(&m, Settings::default()).shapes();
            }
        }
    }
}

// ------------------------------------------------- wrong today

/// A wall cut by a roof whose points are a few micrometres off. The cut body
/// is not watertight, so the window only makes a hole in its two sides.
#[test]
fn issue_602_380_474_1948_opening_after_a_rough_cut() {
    close(mesh("602_opening_after_rough_cut").volume(), 4.8, 1e-3, "volume");
}

/// The volume is right, but surfaces without a thickness are left behind.
#[test]
fn issue_471_sheets_after_a_cut() {
    let m = mesh("471_sheets_after_cut");
    close(m.volume(), 5.674_348, 1e-3, "volume");
    close(m.area(), 43.089, 1e-2, "area");
}

/// The directrix goes back by half a micrometre.
#[test]
fn issue_330_358_1001_directrix_turns_back_a_little() {
    close(mesh("330_reversed_micro_leg").volume(), PI * 0.05 * 0.05 * 2.0, 3e-3, "volume");
}

/// The directrix turns by nearly 180 degrees: the mitre must have an end.
#[test]
fn issue_330_hairpin() {
    let [x, ..] = size(&mesh("330_hairpin"));
    assert!(x < 1.5, "{x} m long");
}

#[test]
fn issue_762_half_space_with_a_far_origin() {
    close(mesh("762_half_space_far_plane").volume(), 0.0005, 1e-3, "volume");
}

/// IFC2X3 allows an IfcProductRepresentation (AutoCAD Architecture 2010).
#[test]
fn sample_acad2010_product_representation() {
    assert_eq!(products("acad2010_product_representation"), [60]);
    solid("acad2010_product_representation", 1.0, 6.0);
}

#[test]
fn issue_9600_product_with_a_blank_guid() {
    assert_eq!(products("9600_blank_guid_product"), [60]);
}

/// A cylinder of radius 5 m and height 2 m.
#[test]
fn issue_9570_large_cylinder_brep() {
    solid("9570_large_cylinder_brep", 50.0 * PI, 70.0 * PI);
}

#[test]
fn issue_7728_cylinder_brep_with_rational_bspline_edges() {
    solid("7728_rational_bspline_brep", 2.0 * PI, 6.0 * PI);
}

/// Curves only are not a failure: there is nothing to draw as a surface.
#[test]
fn issue_452_set_of_curves() {
    let m = load("452_curve_set");
    assert!(matches!(Kernel::new(&m, settings()).shape(60), Ok(None)));
}

/// The spec puts the middle of the bounding box at the origin.
#[test]
fn sample_trapezium_is_centred_on_its_box() {
    let m = load("trapezium_offset");
    let (lo, hi) = Kernel::new(&m, settings()).shape(60).unwrap().unwrap().world_mesh(1.0).bbox().unwrap();
    assert!((lo.x + hi.x).abs() < 1e-9, "{} to {}", lo.x, hi.x);
}

/// A profile that crosses itself, (0,0) (2,2) (2,0) (0,2): a closed body of both halves.
#[test]
fn issue_10359_profile_that_crosses_itself() {
    let (m, warnings) = product("10359_bow_tie_profile", 60).unwrap();
    assert!(m.is_closed() && warnings.is_empty(), "{warnings:?}");
    assert!((m.volume() - 2.0).abs() < 1e-6, "{}", m.volume());
}

/// A cone face as Revit writes it: a line in space, not closed, as the closed
/// profile of a surface of revolution. Radius 5 m, 3 m at the top, height 2 m.
/// The faces of samples 338 and 576 were drawn flat.
#[test]
fn issue_338_revolved_line_in_space() {
    solid("338_revolved_line_in_space", 98.0 / 3.0 * PI, (34.0 + 8.0 * 8f64.sqrt()) * PI);
    let (_, warnings) = product("338_revolved_line_in_space", 60).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
}

/// One opening made of three boxes, the last without its top: the two closed
/// ones are cut, and a warning tells of the third.
#[test]
fn issue_456_opening_partly_open() {
    solid("456_opening_partly_open", 2.8 - 2.0 * 0.2, 2.0 * (14.0 + 1.0 + 0.56) - 4.0 + 1.6);
    let (_, warnings) = product("456_opening_partly_open", 60).unwrap();
    assert_eq!(warnings, ["opening #106: 1 of its 3 pieces are not closed solids; skipped"]);
}

/// A box minus (a long beam minus the half space at its end). The beam is
/// turned by a fraction of a degree and the cut leaves a crack in its skin.
/// It is a solid all the same; it was not subtracted, with a warning.
#[test]
fn issue_995_boolean_minus_a_rough_boolean() {
    let (m, warnings) = product("995_boolean_minus_rough_boolean", 60).unwrap();
    // the web of the beam, 19 mm thick, goes through the box
    close(m.volume(), 1.0 * 0.4 * 0.2 - 0.019 * 0.4 * 0.2, 1e-5, "volume");
    assert!(warnings.is_empty(), "{warnings:?}");
}

/// The beam in the picture of the issue: a larger beam cuts it at one end.
/// The top flange stops 200 mm before the web, the web has a round corner
/// there, and the bottom flange keeps its length.
#[test]
fn issue_995_beam_cut_by_a_beam() {
    // with the default number of segments, as the file is drawn
    let model = load("995_beam_cut_by_beam");
    let k = Kernel::new(&model, Settings::default());
    let mut m = k.shape(60).unwrap().unwrap().world_mesh(k.length_unit);
    m.weld(1e-6);
    let round = 1.0 - PI / 4.0; // of r x r, what a fillet of radius r fills
    let fillets = 2.0 * round * 13.0 * 13.0;
    // sections above and below the underside of the larger beam's top flange
    let top = 300.0 * 18.0 + 11.0 * 16.0 + fillets;
    let rest = 300.0 * 18.0 + 11.0 * 388.0 + fillets;
    let holes = 2.0 * 40.0 * (11.0 * 20.0 + fillets);
    let volume = top * 1000.0 + rest * 1190.5 - round * 18.0 * 18.0 * 11.0 - holes;
    close(m.volume(), volume * 1e-9, 1e-3, "volume");
    // where the flanges end, seen from the start of the beam
    let start = m.bbox().unwrap().0;
    let end = |z: f64| {
        let at = |p: &&ifcnext_core::math::V3| (p.z - start.z - z).abs() < 1e-4;
        m.pos.iter().filter(at).map(|p| p.x - start.x).fold(0.0, f64::max)
    };
    close(end(0.44), 1.0, 1e-4, "top flange");
    close(end(0.0), 1.1905, 1e-4, "bottom flange");
}

/// A box of six faces, each with a colour, cut by an opening: it stays one
/// solid, and is drawn in its colours. What the opening bares has none.
#[test]
fn issue_2824_colours_survive_an_opening() {
    let m = load("2824_box_of_colours");
    let s = Kernel::new(&m, Settings::default()).shape(60).unwrap().unwrap();
    assert_eq!(s.parts.len(), 1);
    assert!(s.parts[0].mesh.is_closed());
    close(s.parts[0].mesh.volume(), 1.0 - 0.25, 1e-9, "volume");
    let drawn = s.by_colour();
    let area = |c: Option<[f32; 4]>| drawn.parts.iter().filter(|p| p.color == c).map(|p| p.mesh.area()).sum::<f64>();
    // the hole goes through bottom and top, 0.5 by 0.5
    close(area(Some([1.0, 0.0, 0.0, 0.5])), 2.0 * 0.75, 1e-9, "red: bottom and top");
    close(area(Some([0.0, 1.0, 0.0, 0.5])), 3.0, 1e-9, "green: three sides");
    close(area(None), 1.0 + 4.0 * 0.5, 1e-9, "the side without a colour and the four walls of the hole");
}
