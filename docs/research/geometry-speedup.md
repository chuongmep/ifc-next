# Faster geometry and rendering: what recent research offers ifcnext

Research notes, 2026-12-21. Question: can ifcnext's geometry pipeline (reading IFC geometry,
booleans, triangulation) and its browser viewer become about 100× faster, and which recent
algorithms or papers (roughly 2020–2026) would help?

Short answer: a cold full re-triangulation cannot get 100× faster on the current hardware. Just
reading the input already takes 1/19 of today's total time. The kernel itself is not the
bottleneck: on the largest test model, two thirds of the convert time goes to the single-threaded
GLB writer. Large factors are possible where work is skipped instead of sped up: caching, reuse,
instancing, pre-tiling. The viewer already gets about 50–150× on re-open from its OPFS tile cache.
Recent mesh-boolean papers are about robustness. They would not speed ifcnext up much, and their
code is C++, which the project does not allow.

## Summary: ranked shortlist

Ranked by expected gain for ifcnext against effort. All gains are for the test machine (20-thread
Intel, Windows, release build). "Measured" means measured here; "estimate" is reasoned from the
measured breakdown.

| # | Change | Scenario | Expected gain | Effort | Basis |
|---|---|---|---|---|---|
| 1 | Make the GLB writer parallel and cheaper: pack positions and indices on the worker threads, no mesh clone per part, write the BIN chunk straight to the file | CLI convert | synthetic 20k: 567 ms → ~200–250 ms (2–2.5×); RME ~1.3× | Small, no new dependency | Measured: the writer takes 397 ms of 567 ms on synthetic 20k |
| 2 | Write shared geometry once in GLB/glTF (several nodes can point at one glTF mesh, or [`EXT_mesh_gpu_instancing`](https://github.com/KhronosGroup/glTF/blob/main/extensions/2.0/Vendor/EXT_mesh_gpu_instancing/README.md)) using the kernel's existing `min_uses_to_share` | CLI convert, file size, any viewer | Triangles written: −66% (synthetic 20k), −60% (RME); writer time and file size drop about as much | Small to medium | Measured triangle counts with `min_uses_to_share = 4` |
| 3 | Persistent mesh cache for the CLI / `serve` (like `.ifcx`: keyed on file size and mtime), and a CLI command that makes the browser's tiles ahead of time | Re-open, first open in the browser | Re-open: the conversion is skipped entirely, ≥100× for big files (the viewer already gets ~50–150× this way); first browser open becomes a cached open plus download | Medium | Documented viewer numbers (see below) |
| 4 | Parallelism inside very large products (split the faces of a big face set / brep across threads, then weld) | Models dominated by one huge product | MyHouseRCP: 98 ms → ~40 ms (≈2.5×), estimate | Medium (output must stay bit-for-bit identical) | Measured: one 199k-face product is 65–80 ms of the 98 ms |
| 5 | Compressed tiles: meshopt vertex/index codec ([`KHR_meshopt_compression`](https://github.com/KhronosGroup/glTF/tree/main/extensions/2.0/Khronos/KHR_meshopt_compression), release candidate), or at least `u16` indices per small batch | Browser cache size, download of pre-made tiles, re-open | Index data ~10× smaller (12 → ~1–1.2 bytes per triangle), vertices 2–4×; load-time gain unverified (depends on whether OPFS I/O or GPU upload is the limit) | Medium: the encoder has to be ported to Rust (the reference is C++) | [meshoptimizer docs](https://meshoptimizer.org/) |
| 6 | `BatchedMesh` / multi-draw for the many small shared geometries of a tile | Viewer frame CPU time | Fewer draw calls on models with many distinct type geometries (RME has 1,022 representation maps); size of the gain not measured | Small to medium | [three.js BatchedMesh](https://threejs.org/docs/pages/BatchedMesh.html) |
| 7 | Cluster LOD (Nanite-style, [meshoptimizer `clusterlod.h`](https://meshoptimizer.org/v1.html)) for dense MEP and furniture | Viewer frame rate while the camera moves, on 10M+ triangle models | Large on dense far-away content (order of magnitude fewer triangles at distance); none on typical buildings | High, port from C++ | [Karis 2021](https://advances.realtimerendering.com/s2021/Karis_Nanite_SIGGRAPH_Advances_2021_final.pdf) |
| 8 | Enable `simd128` for the WebAssembly builds | Browser conversion | Unverified, likely small (≤1.3×) | Trivial (one target feature) | Not measured |

Not worth it for speed: replacing the boolean kernel with recent arrangement or exact booleans,
exact predicates, SIMD STEP parsing, GPU tessellation of IFC, Draco, Hi-Z occlusion culling on
WebGL today. Reasons are in [the last section](#not-worth-it-for-speed).

## Where the time goes today

Measured 2026-12-21 on the `dev` build (`target/release/ifcnext.exe`, built after commit 9ba071a),
Windows 11, 20-thread Intel, files in the OS page cache, `--no-index`, best of three runs.
`ifcnext -f json convert` reports parse and convert seconds itself. To split "convert" further I
wrote a throwaway harness against `ifcnext-core` (scratch folder, not in the repo). It times
`Model::open`, `Kernel::new` + `products()`, `Kernel::shape` over all products in parallel and
serially, and `GlbWriter::add` / `finish` / file write on the collected shapes.

CLI (GLB output, all cores and `-j 1`):

| Model | Products / triangles | parse | convert (j20) | convert (j1) |
|---|---|---|---|---|
| MyHouseRCP, 17.8 MB | 24 / 208,129 | 18 ms | 98 ms | 110 ms |
| RME MEP sample, 33.6 MB | 6,249 / 648,085 | 23 ms | 125 ms | 231 ms |
| synthetic 20,000 cells, 54.2 MB | 80,000 / 4,240,000 | 31 ms | 567 ms | 1,328 ms |

The harness splits the convert step:

| Step | MyHouseRCP | RME | synthetic 20k |
|---|---|---|---|
| `Model::open` (scan) | 10–19 ms | 16–18 ms | 26–40 ms |
| `Kernel::new` + `products()` | 4–5 ms | 27–39 ms | 44–52 ms |
| `shape()` for all products, 20 threads | 66–80 ms | 19–23 ms | 118–137 ms |
| same, 1 thread | 68–83 ms | 81–109 ms | 980–1,096 ms |
| of which openings (synthetic: `openings=false` gives 56 ms / 532 ms) | – | – | ~65 ms / ~470 ms |
| `GlbWriter::add` (serial) | 5 ms | 26 ms | 213 ms |
| `GlbWriter::finish` (JSON + container into memory) | 1 ms | 8 ms | 94–111 ms |
| writing the file | 2 ms | 5 ms | 74–78 ms (118 MB) |

What this shows:

- **Synthetic 20k: the writer dominates.** Tessellating 4.24 M triangles takes ~120 ms on 20
  threads. The GLB writer then takes ~390 ms on one thread (`crates/ifcnext-core/src/export.rs`).
  Per part it clones and transforms the mesh (`p.resolved().into_owned().transformed(..)`), pushes
  bytes one float at a time, builds the JSON with `format!` for 80,000 nodes, and copies the
  118 MB BIN buffer again in `write_glb_container`. The pipeline in
  `crates/ifcnext-convert/src/geometry.rs` overlaps writing with tessellating the next batch, but
  the writer is the slower stage, so it sets the wall time. That is also why 20 threads give only
  2.3× over 1 thread on this file (1,328 → 567 ms), although `shape()` alone scales 7–8×.
- **Booleans are about half of the kernel time on the synthetic model and ~11% of the wall
  time.** Openings off: 56 ms instead of ~120 ms (parallel). Walls cost 30 µs each with their two
  openings. Even infinitely fast booleans would make that convert at most ~1.13× faster.
- **MyHouseRCP is one product.** `#201614` (a "Shoe" `IfcBuildingElementProxy`) is an
  `IfcMappedItem` of an `IfcPolygonalFaceSet` with 199,178 `IfcIndexedPolygonalFace` records:
  176k of the model's 208k triangles. Building it takes 65–80 ms on one thread, and threads cannot
  help because the kernel parallelises per product. Turning welding off saves only ~10 ms, so most
  of the cost is reading the faces, triangulating and orienting them. This was not profiled
  further (no sampling profiler was available without admin rights), so the split inside is
  unverified. After the first call the mapped representation is cached (a second pass takes 2 ms).
- **RME is spread out.** No single stage dominates: open 18 ms, kernel preparation 34 ms (already
  parallel: 83 ms on one thread), shapes 22 ms, writer ~40 ms. The slowest products are slabs,
  40 of them at ~0.4 ms each (the worst 5.6 ms). The slowest 1% of products take 33% of the serial
  time.
- **Reuse exists but GLB does not use it.** With `Settings::min_uses_to_share = 4` (what the web
  stream uses), the triangles that must be written fall from 4.24 M to 1.44 M on synthetic 20k
  (its 20,000 columns are one `IfcRepresentationMap`) and from 648k to 258k on RME (7,169
  instanced parts). `ifcnext convert` keeps the default `0`, and `GlbWriter` expands every
  instance.
- `-vv` logging costs time too: 813 ms instead of ~600 ms on synthetic 20k.

The viewer (`bindings/web`) already has most of the well-known large-model techniques. It was
not re-measured for this note. Its documented numbers (`site/docs/large-models.html`, 1.08 GB
model, Chrome, CPU throttled by heat) are: first open 13.6–14.1 s to the first tile and 32–36 s
fully loaded; opened again from the OPFS cache, 0.09–0.3 s to the first tile and 1.4–2.7 s fully
loaded. What it already does (`ifcnext-three.js`, `ifcnext-worker.js`,
`crates/ifcnext-wasm/src/stream.rs`):

- tiles of ~300k triangles, ordered structure first and then by Morton order, with world bounds
  and a rank;
- `IfcMappedItem` geometry sent once and drawn with one `InstancedMesh` per shared geometry per
  tile;
- `i16`-quantised positions, no normals (flat shading), `u32` indices;
- frustum culling per tile, nearest and most important first;
- a GPU-timed triangle budget per frame with accumulation, so drawing stops once the picture is
  complete;
- a GPU memory budget with eviction, an upload budget per frame, and GPU picking;
- a cache in OPFS that is resumable and keyed without downloading the IFC.

It does not have LOD (stated in the docs), occlusion culling, compressed tiles, multi-draw
batching, or WebGPU.

## How far "100×" can go, per scenario

| Scenario | Today | Floor and why | Realistic target |
|---|---|---|---|
| Cold `convert` to GLB | 98 / 125 / 567 ms | Reading the input (`Model::open`) alone is 10–40 ms. On synthetic 20k that is 1/19 of today, so even with free geometry and output the best possible is ~19×. Writing a 118 MB file costs ~75 ms. 100× is impossible. | 2–2.5× on synthetic 20k (shortlist 1 + 2), ~2.5× on MyHouseRCP (4), 1.3–1.6× on RME (1 + 2) |
| Re-open with a cache (CLI, `serve`) | Full conversion every time | Reading the cached meshes: tens of ms | ≥100× for large files: no tessellation at all (shortlist 3). The browser already does this. |
| Viewer frame rate | Adaptive budget, ~10 ms of GPU per frame, stops when complete | Frames are not slow; the picture is incomplete while the camera moves on very large models | LOD (7) makes moving frames complete on dense models. Occlusion culling pays off only beyond ~100M triangles (see below). A 100× higher frame rate is meaningless at 60 Hz. |
| Viewer load time, first open | 13.6 s to the first tile (1 GB, throttled) | WebAssembly conversion of the whole model | Make the tiles on the server ahead of time (3). The first open then costs about a cached open (0.09–0.3 s to the first tile) plus the download: ≈50–150× to the first tile |
| Viewer load time, re-open | 0.09–0.3 s first tile, 1.4–2.7 s full | OPFS read, decode, GPU upload budget (16 MB per frame, adaptive) | Compressed tiles (5) and `u16` indices cut the bytes read and uploaded; gain unverified, probably < 2× |

## Area 1: mesh booleans

ifcnext today (`crates/ifcnext-core/src/geom`): `boxcut.rs` is an exact fast path for box
openings through box hosts (a 2D rectilinear difference, then an extrusion). `cut.rs` cuts only
the triangles where two many-faced solids meet. `csg.rs` is the BSP-tree fallback, which skips
polygons outside the cutter's bounding box. All of it is `f64` with tuned tolerances (`tol.rs`:
"the mesh output depends on them bit for bit").

| Candidate | What, source, year | Claimed speed-up and data | Fits ifcnext? | License | Expected gain here |
|---|---|---|---|---|---|
| Interactive and Robust Mesh Booleans | Cherchi, Pellacini, Attene, Livesu, [arXiv 2205.14151](https://arxiv.org/abs/2205.14151), 2022 (SIGGRAPH Asia 2022) | "At least one order of magnitude" faster than prior robust methods; meshes up to 200k triangles interactive, millions in batch | No: C++ ([repo](https://github.com/gcherchi/InteractiveAndRobustMeshBooleans)). Inputs must be "manifold, watertight, self-intersections free, and well-oriented", which many IFC solids are not | MIT | Small: booleans are ≤ ~11% of wall time. Compared with robust kernels, not with box fast paths like ifcnext's |
| EMBER | Trettner, Nehring-Wirxel, Kobbelt, [SIGGRAPH 2022, TOG 41(4)](https://www.graphics.rwth-aachen.de/publication/03339) | "Outperforms state-of-the-art algorithms, even inexact ones like QuickCSG, by orders of magnitude" on Thingi10K; exact via plane-based integer coordinates | Not as a dependency (C++ code elsewhere). Its ideas (plane-based exact representation, local early-out subdivision) could be re-implemented in Rust, but the exact output would differ from today's bit-for-bit output and from IfcOpenShell's | Paper only | Same ceiling as above. Worth reading for robustness, not for speed here |
| Fast and Robust Mesh Arrangements using Floating-point Arithmetic | Cherchi, Livesu, Scateni, Attene, [SIGGRAPH Asia 2020](https://history.siggraph.org/?p=213922) | "Virtually as fast as non-robust floating-point" implementations | Building block of the 2022 paper; C++ | – | Robustness, not speed |
| Exact and Efficient Intersection Resolution for Mesh Arrangements | Guo and Fu, [TOG 43(6), 2024](https://mangoleaves.github.io/projects/mesh-arrangements) | Better floating-point filter success than the 2020 method (numbers not verified here) | C++ research code | – | Robustness |
| Exact predicates, exact constructions and combinatorics for mesh CSG | Lévy, [arXiv 2405.12949](https://arxiv.org/abs/2405.12949), 2024/2025 | No speed-up figures in the abstract; thingiCSG dataset | Geogram is C++ | – | Robustness |
| Manifold | [elalish/manifold](https://github.com/elalish/manifold), ongoing | No benchmark numbers on the README or the [design wiki](https://github.com/elalish/manifold/wiki/Manifold-Library); guaranteed manifold output; parallel BVH broad phase | C++ core. Rust crates `manifold-rs` and `manifold-csg` wrap the C++ library, so they are excluded | Apache-2.0 | Excluded (C++) |
| boolmesh | [docs.rs/boolmesh](https://docs.rs/crate/boolmesh/latest), 0.2.3 (2026-11) | Pure Rust, "inspired by" Manifold; depth-4 Menger sponge in ~8 s on one thread / ~4 s multi-threaded (M4) | Pure Rust (`glam`, optional `rayon`), but input must be manifold, and the crate is young and from a single author. The Manifold README mentions a native port called `manifold-rust`; I could not find it on crates.io (unverified) | MPL-2.0 (file-level copyleft) | Not a speed win for walls minus boxes; possibly useful as a robust fallback for complex brep booleans, after an accuracy comparison |

Verdict: ifcnext's boolean cost is already small, because most IFC openings are boxes and take
`boxcut`. These papers are worth reading only if the goal becomes robustness on hard cases
(curved hosts, brep-against-brep), not speed. If that happens, the natural target is a Rust
re-implementation of a plane-based exact approach (EMBER-style) used only behind the current fast
paths, so that the common output does not change.

## Area 2: exact and fast predicates

| Candidate | Source | What it gives | Fits? | Gain |
|---|---|---|---|---|
| Shewchuk adaptive predicates | [`robust` crate](https://docs.rs/robust/latest/robust/), a transcript of Shewchuk's "Adaptive Precision Floating-Point Arithmetic and Fast Robust Predicates" | Exact `orient2d/3d`, `incircle`, `insphere` | Pure Rust | None for speed: an exact predicate is never faster than a plain float test, only correct where that test is ambiguous |
| Indirect predicates | Attene, [Computer-Aided Design, 2020](https://arxiv.org/abs/2105.09772) | Exact predicates on constructed points (line/plane intersections) without building them exactly; a later summary reports 3.86–11.7× over CGAL's lazy exact kernel (summary, unverified) | Would need a Rust port | Speed-up is relative to exact kernels, not to ifcnext's `f64` code. Robustness only |

## Area 3: polygon triangulation and 2D booleans on profiles

ifcnext: `tess.rs` uses ear clipping with holes, O(n²), without spatial hashing. `region.rs`
untangles touching or crossing holes. `delaunay.rs` inserts points and flips edges.

| Candidate | Source | Claim | Fits? | Gain |
|---|---|---|---|---|
| earcut z-order hashing | [mapbox/earcut](https://github.com/mapbox/earcut) (ISC) | 119,680 map polygons (1.9M vertices) in ~445 ms; ear clipping "optimized by z-order curve and spatial hashing"; does not guarantee a correct result on arbitrary input | The idea ports to `tess.rs` in a few dozen lines; keep the current code path for small rings so the output does not change | Only helps profiles with hundreds or thousands of points (the slow-slab tail on RME may be such a case, unverified). Whole-model gain small |
| spade CDT | [spade](https://docs.rs/crate/spade/) | Constrained Delaunay with exact predicates, pure Rust | Fits, but a CDT is more work per polygon than ear clipping on small BIM profiles | Not a speed win |
| i_overlay | [i_overlay](https://docs.rs/crate/i_overlay/5.0.0) | Polygon booleans (union, difference, xor), `i32/f32/f64` APIs; powers `geo`'s booleans | Pure Rust; could replace parts of `region.rs`/`boxcut.rs` rectilinear logic | Robustness and simpler code; speed impact unverified, probably neutral |
| Clipper2 | C++/C#/Delphi | – | Excluded (C++) | – |

## Area 4: IFC-specific work

- **Reuse of mapped and type geometry** is the single most effective IFC-specific technique.
  IfcOpenShell's iterator documents that it "implements caching and reuse"
  ([docs](https://github.com/IfcOpenShell/IfcOpenShell/blob/v0.7.0/src/ifcopenshell-python/docs/ifcopenshell/geometry_iterator.rst?plain=true)).
  xeokit's converter reuses geometry by default and stores quantised, zlib-compressed XKT
  ([xeokit-convert](https://www.github.com/xeokit/xeokit-convert)); a sample 35 MB IFC became a
  1.6 MB XKT (vendor README). That Open's Fragments is a FlatBuffers format with index arrays for
  fast opening ([engine_fragment](https://github.com/ThatOpen/engine_fragment)). ifcnext already
  caches mapped representations in the kernel (`map_cache`) and instances them in the web stream.
  The gap is the GLB/glTF output (shortlist 2).
- **3D Tiles for BIM.** Zhan, Chen and Chen,
  [ISPRS IJGI 10(7) 476, 2021](https://mdpi.com/2220-9964/10/7/476): R-tree tiling of
  subassemblies without simplification, Draco compression, an empty-parent "mask" node instead of
  real LOD. 40–60 fps on an 11M-face model where an octree got 20–40 fps. Load times and draw
  calls were not reported. Cesium reports 80–90% fewer draw calls with tiled design data
  ([vendor blog, 2024](https://cesium.com/blog/2024/12/03/cesium-design-tiler-and-revit-add-in/),
  not peer-reviewed). ifcnext's tiles already follow the same pattern (spatial, structure first).
  The remaining lesson is pre-tiling on the server (shortlist 3) and, if wanted, a 3D Tiles
  export for Cesium users.
- No peer-reviewed paper found on faster IFC geometry *processing* itself (2020–2026). Most IFC
  papers are about visualisation pipelines. The IfcOpenShell mapped-item caching discussion I found
  was on a third-party mirror, not a primary source, so it is not used here.

## Area 5: rendering

| Candidate | Source | Claim | Fits ifcnext viewer? | Gain |
|---|---|---|---|---|
| `BatchedMesh` (multi-draw) | [three.js docs](https://threejs.org/docs/pages/BatchedMesh.html) | Many geometries and transforms in one batch per material, per-object frustum culling, sorting | Yes (WebGL `WEBGL_multi_draw`; minimum three.js version not checked). A tile could draw all its small shared geometries in one multi-draw instead of one `InstancedMesh` each | Fewer draw calls on type-rich models (RME: 1,022 representation maps). Draw-call counts not measured |
| Cluster LOD / Nanite-style | [Karis et al., SIGGRAPH 2021](https://advances.realtimerendering.com/s2021/Karis_Nanite_SIGGRAPH_Advances_2021_final.pdf); [meshoptimizer v1.0 `clusterlod.h`](https://meshoptimizer.org/v1.html) (2025, no API stability promise) | Cluster hierarchy, grouped and simplified with locked borders | Build the clusters in Rust when tiling (port; the reference is C/C++, MIT). Draw coarse clusters while moving and full detail when at rest (the accumulation pass already exists) | Big on dense far-away MEP and furniture; little on plain buildings. High effort |
| Meshlet / vertex / index codec | [meshoptimizer](https://meshoptimizer.org/) (MIT) | Vertex decode 3–6 GB/s, 2–4× smaller; indices ~1–1.2 bytes per triangle; v1 codec ~10% smaller, decoder up to 30% faster ([v1 notes](https://meshoptimizer.org/v1.html)) | Decoder: the JS/wasm decoder is fine in the browser. Encoder: needs a pure-Rust port of the documented bitstream (the `meshopt` Rust crate binds the C++ library). `KHR_meshopt_compression` is a release candidate | Smaller OPFS cache and downloads; load-time gain unverified |
| Hi-Z occlusion culling (WebGPU) | [Kitware VTK, 2024](https://kitware.com/webgpu-occlusion-culling-in-vtk) | ~1.5–1.6× from occlusion alone at 155M–624M triangles; slower below ~100M triangles | Needs WebGPU and, to pay off, GPU-written draw counts. Multi-draw-indirect in Chrome is still experimental behind "Unsafe WebGPU Support" ([Chrome 131 notes](https://developer.chrome.com/blog/new-in-webgpu-131)) | Not now; maybe for very large models later |
| GPU-driven meshlet culling (WebGPU) | [nanite-webgpu](https://github.com/Scthe/nanite-webgpu) (demo) | Per-instance and per-meshlet culling works; the author notes it does not scale well to many distinct objects | BIM has many distinct objects | Research only |
| Instancing in files | [`EXT_mesh_gpu_instancing`](https://github.com/KhronosGroup/glTF/blob/main/extensions/2.0/Vendor/EXT_mesh_gpu_instancing/README.md) (ratified; TRS only, no fallback) | – | For GLB output. Non-uniform IFC transforms (`IfcCartesianTransformationOperator3DnonUniform`) that are not TRS must fall back to copies; plain node reuse of one glTF mesh needs no extension | Part of shortlist 2 |

## Area 6: parsing

`Model::open` scans 17.8–54.2 MB in 10–40 ms (about 1.3–2 GB/s, parallel), and geometry arguments
are decoded lazily per entity, with a hand-written fast path for face index lists
(`solid.rs::face_ring`). simdjson-style structural indexing
([Langdale and Lemire, VLDB Journal 2019](https://arxiv.org/abs/1902.08318), "gigabytes of JSON
per second") would speed up only the scan, which is 5–7% of a convert. The one place where parsing
matters is MyHouseRCP's single 199k-face product, and there intra-product parallelism
(shortlist 4) helps more than SIMD.

## Not worth it (for speed)

- **New boolean kernels (Cherchi 2022, EMBER, Guo 2024, Lévy 2024, Manifold, boolmesh).**
  Booleans are ≤ ~11% of the measured wall time (synthetic 20k). The reference code is C++, which
  the project does not allow. Their inputs must be manifold, which IFC solids often are not. Any
  exact kernel changes the output, which today is pinned bit for bit. Reconsider only for
  robustness.
- **Exact predicates** (`robust`, indirect predicates): they make results correct, not faster.
- **SIMD STEP parsing**: the scan is already 1.3–2 GB/s and a small share of the time.
- **GPU tessellation of IFC** (compute shaders): IFC geometry is graph-shaped and branchy
  (placements, mapped items, profiles, booleans). No paper found that does this for IFC; a
  native CPU convert of 4.24M triangles already takes ~120 ms.
- **Draco**: its decoder is a C++ module compiled to WebAssembly, and its encoder is C++. meshopt
  is the documented fast-decode choice. I did not find a primary benchmark comparing the two, so
  the decode-speed comparison is unverified.
- **Hi-Z occlusion culling now**: the measured gains start at ~100M triangles, and it needs WebGPU
  features that are still experimental in Chrome.
- **Full Nanite-style virtualised geometry**: needs software rasterisation, mesh shaders or
  multi-draw-indirect, which WebGL does not have. Cluster LOD on its own (shortlist 7) gets most
  of the benefit that BIM needs.

## Method and limits of these notes

- Timings come from one machine with warm file caches; the CLI numbers vary ±15% between runs.
  The harness (scratch, not committed) used the public `ifcnext-core` API and `GlbWriter`, the
  same code the CLI calls.
- The browser viewer was not re-measured. Its numbers are those documented in
  `site/docs/large-models.html`.
- Claims marked "unverified" were not checked against a primary source or a measurement. Paper
  speed-ups are the authors' own, on their datasets (Thingi10K and similar), not on IFC.

## What came of shortlist 1, 2 and 4 (2026-12-21)

Built in `perf/faster-glb`, measured against the `dev` build these notes started from: release
builds, medians of nine alternating runs of `ifcnext convert` to GLB on 20 threads, process start
and parsing included.

| Model | Before | After | GLB with `--instances 2` |
|---|---|---|---|
| MyHouseRCP | 151 ms | 123 ms (×1.23) | 3.8 MB, as before |
| RME MEP sample | 159 ms | 151 ms (×1.05, within the noise) | 15.6 → 7.8 MB |
| synthetic 20,000 cells | 653 ms | 433 ms (×1.51) | 118 → 61 MB |

- Shortlist 1 (the writer): packing in a second parallel pass on the writer's side gained
  nothing, because its tasks queued behind the shape tasks on the same pool. Packing in the task
  that builds the shape did. The output is byte for byte the same.
- Shortlist 2 (shared geometry once) is the `--instances N` option. It is mostly a size gain;
  the time is about that of shortlist 1.
- Shortlist 4 (inside a large product): parallel items and parts, gated by size, so models of
  many small products do not pay for it. It helps only models like MyHouseRCP.
- With one thread nothing got slower (×1.01–1.06).

None of these is an algorithm from the papers above; the profile showed the time is not where
those algorithms work. The larger multipliers are still the cache and pre-built tiles of
shortlist 3.
