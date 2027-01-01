# Design, geometry coverage and limits

The technical background that used to live in the README.

## Design

* **Schema-agnostic.** IfcOpenShell generates C++ classes from the EXPRESS
  schemas. This project relies instead on attribute positions, which are
  identical in IFC2X3, IFC4 and IFC4X3. A product is detected structurally: a
  GlobalId, an ObjectPlacement, and a Representation that points to an
  `IfcProductDefinitionShape`. Any schema in that family works without
  generated code.
* **Out-of-core.** Files are memory-mapped, never copied into RAM. The index
  costs about 12 bytes per entity (offset and type packed in one `u64` per id,
  plus per-type lists) and can be saved next to the file and memory-mapped on
  the next open. Exports stream in batches. See `bench/RESULTS.md`.
* **Parallel zero-copy parsing.** The DATA section is split into chunks on
  statement boundaries and indexed with `memchr` in parallel. If a boundary
  ever lands inside a multi-line string, a sequential scan takes over. The
  arguments of an entity are decoded lazily, only when it is read, into
  values that borrow the file buffer.
* **Editing as an overlay.** An editor keeps the original mapped and records
  replaced, added and deleted entities in a small overlay. Saving copies the
  untouched bytes straight from the mapping, so the cost is one sequential
  pass, and memory holds only the edits. Edits replace single arguments or list
  items in the raw text, so the values around them keep their exact bytes. The
  indexes that edits need (property sets of an object, GlobalIds, users of a
  property) are built on first use, from the relationship and property entities
  only. New elements reuse the writer in an append mode: it numbers entities
  after the file's largest id and hands its relationships back to be merged
  into the file's own.
* **Parallel geometry.** Placements are resolved once, mapped representations
  are cached and instanced, and products are meshed with rayon. A panic or
  error in one product cannot stop the whole conversion.

## Geometry coverage

Extruded (incl. tapered), revolved, swept-disk and directrix sweeps (mitred
joints, rotation-minimising frames); every parameterised profile (rectangle,
rounded and hollow rectangles, circle, hollow circle, ellipse, I, asymmetric
I, L, T, U, C, Z, trapezium, with fillets); arbitrary profiles (with voids,
open, centre-line), derived, mirrored and composite profiles. Curves:
polyline, indexed poly curve with arcs, composite, trimmed (circle, ellipse,
line, polyline), conics, rational B-splines, offset curves. Solids: faceted
and advanced breps (faces on planes, cylinders, spheres, tori, B-spline surfaces,
surfaces of revolution and of extrusion, triangulated in parameter space), triangulated and polygonal face sets (incl. `PnIndex` and
faces with voids), shell- and face-based surface models, CSG primitives,
`IfcBooleanResult`/`IfcBooleanClippingResult` (union, difference,
intersection), plain, boxed and polygonal-bounded half spaces, mapped items
with uniform and non-uniform transformation operators, openings. Colours
come from styled items, then from material styles, then from per-type
defaults. SI prefixes and conversion-based units (feet, degrees) are
supported.

### Robustness fixes built in

| Problem in real-world files | Handling |
|---|---|
| Non-orthogonal or parallel `RefDirection`, zero-length axes | Gram–Schmidt repair, IFC default axes |
| Negative extrusion depth, downward extrusions | Direction flipped; output always outward-facing |
| Inverted brep / tessellation orientation | Closed shells re-oriented by signed volume |
| Mirroring transforms (negative determinant) | Triangle winding flipped automatically |
| Duplicate, closing, collinear or spike points | Rings cleaned before triangulation |
| Wrong ring orientation (CW outer, CCW holes) | Normalised |
| Face bounds without an `IfcFaceOuterBound` marker | Largest loop is used as the outer bound |
| Degree values in radian models (trims, revolve angles) | Detected and converted |
| Composite segments stored backwards | Re-oriented to connect |
| Opening not closed / degenerate | Skipped with a warning instead of corrupting the host |
| Opening written for an element made of parts (`IfcRelAggregates`) | Also cut out of the parts, at any depth, except the doors and windows that fill it |
| Boolean operand that cannot be built | Left out with a warning; the product is kept. Fails instead where leaving it out would cut too much, or in an intersection |
| Product whose whole body cannot be built | Reported as an error, not dropped |
| Arcs of large radius | Divided so that no chord is over 1 mm from the arc, with at least `segments` (24) per circle |
| T-junctions after booleans | Repaired, so results are watertight |
| Closed solid written as a surface model, some faces reversed | Faces wound consistently, each separate piece outward: a solid with a volume |
| Half space boundary whose segments are further apart than they are long | Cut with the whole plane, with a warning |
| Details finer than the 0.01 mm weld | The mesh is kept as written where only that one is closed |
| Large coordinates (georeferenced models) | Booleans run in object space; `--center` on export |
| Out-of-range indices, dangling references, cyclic placements | Skipped or guarded, never panic |
| Shared boolean operands, nested curves and profiles | Built once per representation item |
| Nested mapped items / composite curves that multiply output | At most 2^24 triangles per product, mapped representation and solid (over it: the product fails, later uses of that mapped representation fail at once); at most 2^22 curve/profile points per representation item (over it: the item is dropped with a warning) |
| Thousands of repeated warnings | At most 1000 per product, plus one line saying the rest were dropped |

## Performance

Measured on a synthetic model of 56 MB with 880k entities and 80k products,
40k of which have two openings each. It produces 5.3M triangles on a
20-thread CPU (`cargo run --release --example gen -- bench.ifc 20000`).

| Step | Time |
|---|---|
| Parse and index | 0.06 s (~800 MB/s) |
| Geometry incl. booleans, 20 threads | 0.47 s |
| Geometry, 1 thread | 4.3 s |
| Write GLB / STL / OBJ | 0.39 s / 0.15 s / 0.94 s |

## Not covered (compared with IfcOpenShell)

See also the measured comparison in [bench/COMPARISON.md](../bench/COMPARISON.md).

The following parts of IfcOpenShell have no equivalent here:

* most of the editing API (`ifcopenshell.api`): ifcnext edits attributes, property
  and quantity sets, deletes elements (with their openings, fillings and parts) and
  adds building elements to existing storeys, but does not move or re-shape
  existing geometry, re-assign containers, types or materials, edit classification,
  documents, systems or structural models, or purge unused geometry
* predefined property sets (`IfcDoorPanelProperties`, `IfcWindowLiningProperties`, ...): listed by name, attributes not read
* BCF (IDS 1.0 files are checked by `ifcnext validate --rules FILE.ids`)
* SVG, Collada, STEP, IGES and HDF5 output

The BSP booleans are exact for typical walls and openings. For very complex
operands they may produce more triangles than OpenCASCADE would.
