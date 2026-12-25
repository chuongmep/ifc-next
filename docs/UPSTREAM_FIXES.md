# Upstream IfcOpenShell geometry bugs vs. ifcnext

This page lists geometry bugs reported against upstream
[IfcOpenShell](https://github.com/IfcOpenShell/IfcOpenShell), many of them
open for years, and how our kernel (`crates/ifcnext-core/src/geom/`, `tess.rs`,
`mesh.rs`) handles each one.

Every row has a minimal hand-written IFC reproduction in
`crates/ifcnext-core/tests/fixtures/upstream/` and a test in
`crates/ifcnext-core/tests/upstream.rs`. The tests check analytic volumes,
bounding boxes and watertightness. Run them with:

```
cargo test -p ifcnext-core --test upstream
```

The Status column uses these values:

- **fixed here**: the test failed on our kernel before the change listed in
  "Changes made" below, and passes now.
- **already correct**: the test passed on our kernel without changes.
- **not applicable**: the bug is in a part of IfcOpenShell we do not have,
  such as authoring tools or volume units.
- **not fixed**: the reason is given in the row.

Issue states and dates are as of 2026-12-08. Several closed issues are
regressions that upstream fixed; they are kept as regression tests here.

## Curves

| Issue | Symptom upstream | Status | Test |
|---|---|---|---|
| [#9768](https://github.com/IfcOpenShell/IfcOpenShell/issues/9768) (open) | A reversed arc (IfcCompositeCurveSegment SameSense=.F.) joins the profile vertices in the wrong order, and the area is 14–19 % off. Rounded rectangles also lose area. | already correct | `composite_curve_segment_same_sense`, `rounded_rectangle_area` |
| [#10387](https://github.com/IfcOpenShell/IfcOpenShell/issues/10387) (closed) | An IfcSweptDiskSolid whose directrix starts with a reversed arc comes out inside-out or open, and its volume changes under translation. | already correct | `swept_disk_reversed_arc_start` |
| [#8050](https://github.com/IfcOpenShell/IfcOpenShell/issues/8050) (open) | A cached curve reused with SameSense=.F. is reversed in place, which gives nondeterministic output across threads. | already correct (curves are never mutated or shared) | `shared_reversed_curves_are_deterministic` |
| [#498](https://github.com/IfcOpenShell/IfcOpenShell/issues/498) (closed) | An IfcTrimmedCurve whose BasisCurve is another IfcTrimmedCurve (Revit), with trims in degrees, is mis-built. | **fixed here** | `trimmed_curve_of_trimmed_curve` |
| [#4960](https://github.com/IfcOpenShell/IfcOpenShell/issues/4960) (closed) | The bulge of an IfcArcIndex in an IfcIndexedPolyCurve is mirrored. | already correct | `indexed_poly_curve_arc_bulges_through_mid_point` |
| — (found while testing) | An IfcTrimmedCurve on an IfcBSplineCurveWithKnots trimmed by IfcParameterValue reads the parameters as polyline vertex indices instead of knot-space values. | **fixed here** | `trimmed_bspline_by_parameter` |
| — | A trimmed circle with SenseAgreement .F. must give the 270° arc. A trimmed IfcLine must honour the IfcVector magnitude. | already correct | `trimmed_circle_against_sense`, `trimmed_line_uses_vector_magnitude` |

## Profiles

| Issue | Symptom upstream | Status | Test |
|---|---|---|---|
| [#5267](https://github.com/IfcOpenShell/IfcOpenShell/issues/5267) (closed) | IfcArbitraryProfileDefWithVoids with several voids: the voids are ignored. | already correct (any void winding is accepted) | `profile_with_several_voids` |
| [#1348](https://github.com/IfcOpenShell/IfcOpenShell/issues/1348) (closed) | An IfcExtrudedAreaSolidTapered of a profile with voids loses its hole (wrong orientation). | already correct | `tapered_extrusion_keeps_voids` |
| [#5891](https://github.com/IfcOpenShell/IfcOpenShell/issues/5891) (closed) | A tapered extrusion of an IfcCircleHollowProfileDef is wrong. | already correct | `tapered_extrusion_keeps_voids` |
| [#567](https://github.com/IfcOpenShell/IfcOpenShell/issues/567) (closed) | A thin-walled IfcCircleHollowProfileDef (t=2 on r=125) gives a skewed, unclosed end face. | already correct | `thin_walled_circle_hollow_profile` |
| [#10336](https://github.com/IfcOpenShell/IfcOpenShell/issues/10336) (open) | IfcCenterLineProfileDef ignores Thickness: the bare centre line is swept. | already correct | `center_line_profile_thickness` |
| [#9744](https://github.com/IfcOpenShell/IfcOpenShell/issues/9744) (closed) | IfcIShapeProfileDef FilletRadius makes 0.7 hang and 0.8 drop the fillets. | **fixed here**: the area was already right, but the end caps had T-junctions, so the solid was not watertight | `i_shape_fillets_and_flange_edges` |
| [#2631](https://github.com/IfcOpenShell/IfcOpenShell/issues/2631) (closed) | IfcIShapeProfileDef FlangeEdgeRadius is not applied. | already correct | `i_shape_fillets_and_flange_edges` |
| [#10043](https://github.com/IfcOpenShell/IfcOpenShell/issues/10043) (closed) | IfcDerivedProfileDef applies the rotation of its 2D operator twice. | already correct | `derived_profile_rotated_once` |

## Swept solids

| Issue | Symptom upstream | Status | Test |
|---|---|---|---|
| [#9571](https://github.com/IfcOpenShell/IfcOpenShell/issues/9571) (open) | The IfcSweptDiskSolid start cap is wound inside-out, so the volume depends on the directrix direction (0.99 vs 0.33). | already correct | `swept_disk_volume_independent_of_direction` |
| [#8106](https://github.com/IfcOpenShell/IfcOpenShell/issues/8106) (open), [#9511](https://github.com/IfcOpenShell/IfcOpenShell/issues/9511) (open) | An IfcSweptDiskSolid on an IfcIndexedPolyCurve with an IfcArcIndex is silently dropped by the CGAL kernels. | already correct | `swept_disk_on_indexed_poly_curve_with_arc` |
| [#5859](https://github.com/IfcOpenShell/IfcOpenShell/issues/5859) (closed) | IfcSweptDiskSolid InnerRadius is ignored. | already correct | `swept_disk_reversed_arc_start` (hollow disk) |
| [#4094](https://github.com/IfcOpenShell/IfcOpenShell/issues/4094) (open), [#2322](https://github.com/IfcOpenShell/IfcOpenShell/issues/2322) (closed) | IfcSweptDiskSolidPolygonal FilletRadius has no effect. | **fixed here** | `swept_disk_polygonal_fillet_radius` |
| [#9256](https://github.com/IfcOpenShell/IfcOpenShell/issues/9256) (open) | An opening in a swept-disk bar trims the directrix range instead of subtracting a solid, so the part below the opening is lost. | already correct | `swept_disk_opening_is_a_solid_subtraction` |
| — (found while testing) | An IfcSweptDiskSolid along a closed directrix (a full IfcCircle, or a polyline that returns to its start) is swept as an open, capped tube, and one segment is missing. | **fixed here** | `swept_disk_along_closed_directrix` |
| [#1541](https://github.com/IfcOpenShell/IfcOpenShell/issues/1541) (open) | IfcSurfaceCurveSweptAreaSolid segments overrun the corners of a polyline directrix instead of being mitred, which gives non-manifold geometry. | already correct | `surface_curve_swept_area_is_mitred` |
| [#2598](https://github.com/IfcOpenShell/IfcOpenShell/issues/2598) (open) | IfcFixedReferenceSweptAreaSolid is not displayed. | already correct | `fixed_reference_swept_area` |
| [#1030](https://github.com/IfcOpenShell/IfcOpenShell/issues/1030) (open) | A circle revolved about an axis through its centre (a sphere) is rendered as a flat circle. | **fixed here**: we produced zero volume, because the two sides of the axis cancelled out | `revolved_circle_is_a_sphere` |
| [#3540](https://github.com/IfcOpenShell/IfcOpenShell/issues/3540) (open) | IfcRevolvedAreaSolidTapered ignores EndSweptArea. | **fixed here** | `revolved_tapered_uses_end_profile` |
| [#10183](https://github.com/IfcOpenShell/IfcOpenShell/issues/10183) (open) | Plane-angle units are not converted (2π read as 6.28°). | already correct for geometry: we convert by the model's IfcConversionBasedUnit. Copying assets between models is not applicable. | `plane_angle_unit_degrees` |

## Mapped items

| Issue | Symptom upstream | Status | Test |
|---|---|---|---|
| [#6841](https://github.com/IfcOpenShell/IfcOpenShell/issues/6841) (closed) | IfcCartesianTransformationOperator3DnonUniform Scale2 and Scale3 are not applied. | already correct (also covers rotated axes and a mirroring negative scale) | `mapped_item_non_uniform_scale` |
| [#970](https://github.com/IfcOpenShell/IfcOpenShell/issues/970) (open) | A mapped 2D Annotation representation is placed wrongly. | not applicable: we only mesh Body representations | — |

## Half-spaces and booleans

| Issue | Symptom upstream | Status | Test |
|---|---|---|---|
| [#9767](https://github.com/IfcOpenShell/IfcOpenShell/issues/9767) (open) | IfcHalfSpaceSolid clips correctly only for "normal down, AgreementFlag .T.". Vertical planes are ignored, and IfcPolygonalBoundedHalfSpace acts unbounded. | already correct | `half_space_normal_and_agreement_flag`, `polygonal_bounded_half_space_is_bounded` |
| [#616](https://github.com/IfcOpenShell/IfcOpenShell/issues/616) (open), [#1015](https://github.com/IfcOpenShell/IfcOpenShell/issues/1015) (open) | IfcBooleanClippingResult with an IfcPolygonalBoundedHalfSpace fails or is not applied. | already correct (on the minimal case; the original files are not public) | `polygonal_bounded_half_space_is_bounded` |
| [#10073](https://github.com/IfcOpenShell/IfcOpenShell/issues/10073) (open) | The half-space box margin leaves 10 m spikes on thin clipped solids. | already correct | `half_space_on_thin_sheet_leaves_no_spikes` |
| [#10407](https://github.com/IfcOpenShell/IfcOpenShell/issues/10407) (closed) | When a hole is tangent to an end cut, either the cut or the hole silently disappears. | already correct | `hole_tangent_to_end_cut_keeps_both` |

## Openings

| Issue | Symptom upstream | Status | Test |
|---|---|---|---|
| [#10024](https://github.com/IfcOpenShell/IfcOpenShell/issues/10024) (open) | An opening profile with a back-and-forth (spike) point is subtracted wrongly, with no warning. | already correct | `opening_with_degenerate_profile_point` |
| [#6287](https://github.com/IfcOpenShell/IfcOpenShell/issues/6287) (open) | An opening whose outline touches itself (rectangles joined by zero-width bridges, from Allplan) gives wrong cut-outs. | **fixed here**: the opening used to be dropped | `opening_with_self_touching_outline` |
| [#10076](https://github.com/IfcOpenShell/IfcOpenShell/issues/10076) (open) | A void on an open IfcTriangulatedFaceSet (a TIN terrain) adds the walls of the opening body (OpenCASCADE) or returns nothing (CGAL). | **fixed here**: we also added the opening's faces below the terrain | `opening_in_open_surface_trims_it` |

## Face sets and B-reps

| Issue | Symptom upstream | Status | Test |
|---|---|---|---|
| [#3434](https://github.com/IfcOpenShell/IfcOpenShell/issues/3434) (closed) | IfcTriangulatedFaceSet PnIndex is ignored. | already correct | `triangulated_face_set_pn_index` |
| [#10296](https://github.com/IfcOpenShell/IfcOpenShell/issues/10296) (closed) | A face set with one reversed face comes back inside-out or open. | **fixed here**: we left the mesh open | `inconsistently_wound_face_sets_are_reoriented` |
| — | IfcIndexedPolygonalFaceWithVoids (no upstream report found) | already correct | `polygonal_face_with_voids` |
| [#9570](https://github.com/IfcOpenShell/IfcOpenShell/issues/9570) (open) | An IfcAdvancedBrep box with a cylindrical through-hole (an IfcAdvancedFace on an IfcCylindricalSurface, SameSense=.F.) has 12.9 % too much volume. | **fixed here**: the seamless cylinder face was triangulated as a flat disc, which left the solid open | `advanced_brep_cylindrical_hole` |
| [#5502](https://github.com/IfcOpenShell/IfcOpenShell/issues/5502) | A sweep along an IfcGradientCurve. | supported here, with the other IFC4X3 alignment curves | `solids_along_an_alignment` |
| [#2631](https://github.com/IfcOpenShell/IfcOpenShell/issues/2631), second half | FlangeSlope of an IfcIShapeProfileDef. | **fixed here**: the thickness of a sloped flange is that at a quarter of the width, as in the section tables | `tapered_sections_have_the_area_of_the_tables` |

## Units

| Issue | Symptom upstream | Status | Test |
|---|---|---|---|
| [#9294](https://github.com/IfcOpenShell/IfcOpenShell/issues/9294) (open) | An IfcProjectLibrary breaks unit detection, so a mm model comes out 1000× too large. | already correct | `project_library_does_not_hide_project_units` |
| [#9278](https://github.com/IfcOpenShell/IfcOpenShell/issues/9278) (closed) | The SI prefix is applied linearly to VOLUMEUNIT and AREAUNIT. | not applicable: the kernel only reads length and plane-angle units, and those prefixes are linear | — |

## Second study, 2026-12-25

All issues that were opened, closed or updated in the 12 months before this
date were read, not only those about geometry. The cases that apply to ifcnext
are kept as tests, so that nobody has to write them again:

- geometry: `crates/ifcnext-core/tests/ifcopenshell_issues.rs`
- properties, filters, edits, colours, clashes, schedules, validation and IDS:
  `crates/ifcnext-cli/tests/ifcopenshell_issues.rs`
- fixtures, written by hand: `crates/ifcnext-core/tests/fixtures/ifcopenshell/`

The name of a test starts with the number of its issue. A test marked
`#[ignore = "known bug: ..."]` or `"missing feature: ..."` describes the right
result and fails today. The change that fixes the bug removes that line. To run
them:

```
cargo test -p ifcnext-core -p ifcnext-cli --test ifcopenshell_issues -- --ignored
```

What fails today (a dash: found in a sample file, no issue):

| Issue | What is wrong here | Test |
|---|---|---|
| [#602](https://github.com/IfcOpenShell/IfcOpenShell/issues/602), [#380](https://github.com/IfcOpenShell/IfcOpenShell/issues/380), [#474](https://github.com/IfcOpenShell/IfcOpenShell/issues/474), [#1948](https://github.com/IfcOpenShell/IfcOpenShell/issues/1948) | An opening in a body that a cut left a few micrometres open is only trimmed: the hole has no reveals. | `issue_602_380_474_1948_opening_after_a_rough_cut` |
| [#471](https://github.com/IfcOpenShell/IfcOpenShell/issues/471), [#678](https://github.com/IfcOpenShell/IfcOpenShell/issues/678), [#546](https://github.com/IfcOpenShell/IfcOpenShell/issues/546), [#349](https://github.com/IfcOpenShell/IfcOpenShell/issues/349) | Sheets without thickness stay after a cut, and the area is too large. | `issue_471_sheets_after_a_cut` |
| [#330](https://github.com/IfcOpenShell/IfcOpenShell/issues/330), [#358](https://github.com/IfcOpenShell/IfcOpenShell/issues/358), [#1001](https://github.com/IfcOpenShell/IfcOpenShell/issues/1001) | A swept disk whose directrix turns back by micrometres, or by nearly 180°, gets spikes. | `issue_330_358_1001_directrix_turns_back_a_little`, `issue_330_hairpin` |
| [#762](https://github.com/IfcOpenShell/IfcOpenShell/issues/762) | A half space whose plane has its origin far away is built too large, and the cut loses its precision. | `issue_762_half_space_with_a_far_origin` |
| [#9570](https://github.com/IfcOpenShell/IfcOpenShell/issues/9570), [#7728](https://github.com/IfcOpenShell/IfcOpenShell/issues/7728) | The wall of a large cylinder in an IfcAdvancedBrep caves in. | `issue_9570_large_cylinder_brep`, `issue_7728_cylinder_brep_with_rational_bspline_edges` |
| [#9600](https://github.com/IfcOpenShell/IfcOpenShell/issues/9600), [#9830](https://github.com/IfcOpenShell/IfcOpenShell/issues/9830) | A product without a valid GlobalId is left out without a warning. | `issue_9600_product_with_a_blank_guid` |
| — | IfcProductRepresentation of IFC2X3 is not read, so the product has no shape. | `sample_acad2010_product_representation` |
| [#452](https://github.com/IfcOpenShell/IfcOpenShell/issues/452) | A set of curves only is counted as a failure. | `issue_452_set_of_curves` |
| [#10359](https://github.com/IfcOpenShell/IfcOpenShell/issues/10359) | A profile that crosses itself gives an open body without a warning. | `issue_10359_profile_that_crosses_itself` |
| — | IfcTrapeziumProfileDef is centred on its bottom line, not on its box (the text of the standard allows both). | `sample_trapezium_is_centred_on_its_box` |
| [#5093](https://github.com/IfcOpenShell/IfcOpenShell/issues/5093) | The colour of the material of a type is not used. | `issue_5093_colour_of_the_material_of_the_type` |
| [#2824](https://github.com/IfcOpenShell/IfcOpenShell/issues/2824) | IfcIndexedColourMap is not read. | `issue_2824_indexed_colour_map` |
| [#6702](https://github.com/IfcOpenShell/IfcOpenShell/issues/6702) | Textures are not exported. | `issue_6702_texture` |
| [#5195](https://github.com/IfcOpenShell/IfcOpenShell/issues/5195) | A list given to `set_property` is written as one text. | `issue_5195_set_a_property_with_a_list` |
| [#10307](https://github.com/IfcOpenShell/IfcOpenShell/issues/10307) | IfcLogical UNKNOWN is shown as no value. | `issue_10307_unknown_is_a_value` |
| [#9583](https://github.com/IfcOpenShell/IfcOpenShell/issues/9583) | Lining and panel properties of doors and windows, table values and reference values are left out. | `issue_9583_lining_and_panel_properties`, `property_kinds_that_are_left_out` |
| [#10523](https://github.com/IfcOpenShell/IfcOpenShell/issues/10523) | There is no filter by classification. | `issue_10523_filter_by_classification` |
| [#9831](https://github.com/IfcOpenShell/IfcOpenShell/issues/9831) | An IDS file that breaks its own schema is used all the same. | `issue_9831_ids_without_a_property_name` |
| [#10434](https://github.com/IfcOpenShell/IfcOpenShell/issues/10434) | IDS: the parents of a classification reference are not looked at. | `issue_10434_ids_classification_sub_reference` |
| [#10595](https://github.com/IfcOpenShell/IfcOpenShell/issues/10595) | `validate` without `--schema` says nothing about two objects with one GlobalId. | `issue_10595_duplicate_guid_in_a_plain_check` |
| [#8245](https://github.com/IfcOpenShell/IfcOpenShell/issues/8245), [#9128](https://github.com/IfcOpenShell/IfcOpenShell/issues/9128), [#9134](https://github.com/IfcOpenShell/IfcOpenShell/issues/9134) | The work calendar of the model is not written to XER. | `issues_9128_9134_8245_work_calendar` |
| [#6498](https://github.com/IfcOpenShell/IfcOpenShell/issues/6498) | `.ifczip` cannot be read. | `issue_6498_ifczip` |

## Not fixed

These upstream bugs are in areas the kernel does not cover yet:

- **Self-crossing face loops**
  ([#10359](https://github.com/IfcOpenShell/IfcOpenShell/issues/10359)). We
  do not cut self-intersecting polyloops into cycles. Such faces are
  ear-clipped as given.

## Changes made

- **`geom/solid.rs`**
  - `sweep` sweeps closed directrices all the way round, mitred at the seam
    and without caps. A full IfcCircle or IfcEllipse directrix is closed
    explicitly.
  - `fillet_path` rounds the corners of an IfcSweptDiskSolidPolygonal
    directrix with FilletRadius.
  - `revolve` blends into EndSweptArea (IfcRevolvedAreaSolidTapered).
  - `revolve` uses `split_at_axis` to split a profile that crosses the axis
    and revolves each side. The two sides are unioned once the sweep passes
    half a turn.
  - `cylinder_band` triangulates a cylindrical face bounded by two full
    circles, with its normal following the face's SameSense.
  - Face sets and B-reps that are not closed get
    `Mesh::orient_consistently` before the outward check.
- **`geom/curve.rs`**
  - B-spline trimming parameters are knot values (`bspline_range`).
  - A trimmed curve of a trimmed curve uses the innermost basis curve.
- **`geom/profile.rs`**: `Profile::split` / `split_ring` split rings that
  pass through the same point twice into simple rings. Keyhole pieces become
  holes, and the other pieces become separate profiles.
- **`geom/csg.rs`**: `trim` removes the part of a mesh inside a cutter
  without adding the cutter's faces.
- **`geom/opening.rs`**: openings in open surfaces use `trim`.
- **`tess.rs`**: the ear clipper keeps "straight" vertices (collinear points
  lying between their neighbours) instead of dropping them. Dropping them
  left T-junctions against the side faces of extrusions.
- **`mesh.rs`**: `Mesh::orient_consistently` flood-fills triangle winding
  across manifold edges. Each patch keeps the winding of the majority of its
  triangles.
