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
