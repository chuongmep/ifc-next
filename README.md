# ifc-open-next

A from-scratch Rust reimplementation of the core of
[IfcOpenShell](https://github.com/IfcOpenShell/IfcOpenShell): IFC parsing,
geometry tessellation and an IfcConvert-style command line. It is pure Rust with a
handful of dependencies (`memchr`, `rayon`, `memmap2`, `clap`, `serde_json`) and needs
no OpenCASCADE, CGAL or code generation.

```
crates/ifcnext       library: parser, geometry kernel, queries, exporters, metadata
crates/ifcnext-cli   `ifcnext` binary (agent/data oriented, see docs/CLI.md)
crates/ifcnext-ffi   stable C ABI (9 functions) used by every language binding (docs/ABI.md)
bench/              scaling benchmarks (bench/RESULTS.md)
```

## Use it from any language (SDK)

Everything (open, info, count, group, elements, entities, and future
operations) is available from 12 language families. Install the package for your
language and use it: the native library for Windows, Linux and macOS (x64 and ARM64)
is inside, nothing to build.

```sh
pip install ifcnext                 # Python
npm install ifcnext                 # Node.js / Bun / TypeScript
dotnet add package Ifcnext          # C#, F#, VB
gem install ifcnext                 # Ruby
cargo add ifcnext                   # Rust
# Java/Kotlin: io.github.chuongmep:ifcnext · PHP: Composer zip · C/C++: ifcnext-c-<version>-<platform>.zip
```

> Not on the public registries yet: CI builds and tests the packages on every commit
> (`packaging/`, `.github/workflows/ci.yml`) and a version tag publishes them. Until the
> first release, install the files from a CI run, e.g. `pip install ./ifcnext-0.1.0-py3-none-win_amd64.whl`.
> Building the library yourself (`cargo build --release -p ifcnext-ffi`, then
> `IFCNEXT_LIB`) is covered under "Advanced: build from source" in each SDK guide.

| Language | File | Status |
|---|---|---|
| Rust | the `ifcnext` crate | tested |
| C / C++ | `crates/ifcnext-ffi/include/ifcnext.h`, `bindings/cpp/ifcnext.hpp` | tested |
| Python | `bindings/python/ifcnext.py` (ctypes, no install) | tested |
| Node.js / Bun / TypeScript | `bindings/node/` (koffi) | tested |
| .NET (C#, F#, VB) | `bindings/dotnet/Ifcnext.cs` | tested |
| Java / Kotlin | `bindings/java/`, `bindings/kotlin/` (JDK 22+ FFM) | written, not run yet |
| Go | `bindings/go/` (cgo) | written, not run yet |
| Swift | `bindings/swift/` | written, not run yet |
| Ruby | `bindings/ruby/ifcnext.rb` (Fiddle) | written, not run yet |
| PHP | `bindings/php/Ifcnext.php` (FFI) | written, not run yet |
| WebAssembly | `bindings/wasm/` | blocked on an ABI allocator export |

```python
import ifcnext                      # pip install ifcnext
with ifcnext.open("model.ifc") as m:
    print(m.count(types=["IfcWall"]))
    for rec in m.elements(types=["IfcDoor"], select=["guid", "name", "storey"]):
        print(rec)
```

`powershell -File bindings/test_all.ps1` builds the library and runs every
binding's smoke test whose toolchain is installed. "Not run yet" means that
toolchain was not available on the test machine. See `bindings/README.md`.

## HTTP API and MCP server (self-hosted)

```sh
ifcnext serve --root ./models                 # HTTP API + MCP at /mcp, http://127.0.0.1:8080
ifcnext mcp --root ./models                   # MCP over stdio, for Claude Desktop / Claude Code / VS Code
curl 'http://127.0.0.1:8080/v1/count?model=house.ifc&types=IfcDoor'
claude mcp add ifcnext -- ifcnext mcp --root ./models
```

The server is read-only and confined to `--root`. Binding a non-local address requires
a token (`IFCNEXT_TOKEN`), and `elements` streams NDJSON with flat memory. To run it for
a team, use `docker compose up -d` (see `Dockerfile`, `compose.yaml`) or
`deploy/ifcnext.service` (systemd). Guides: `site/docs/http-api.html`, `mcp.html`,
`self-hosting.html`.

## Documentation

The full guide is a static website in `site/` (no build step): quickstart, querying,
large models, geometry, AI agents, CLI and C ABI references, bindings, benchmarks.
Open `site/index.html`, or run `node site/tools/serve.mjs` for http://localhost:4173.
`node site/tools/check.mjs` checks every link and runs every example marked as
verified against the real binary.

## Build and test

```powershell
cargo build --release          # binary: target/release/ifcnext(.exe)
cargo test --workspace         # unit + integration + CLI + C ABI tests
python -m unittest discover -s packaging/tests            # packaging tools
python -m unittest discover -s bindings/python -p "test_*.py"   # needs IFCNEXT_LIB
```

## CI/CD and releases

- `ci.yml` (every push / PR): version check, Rust tests + clippy on Windows/Linux/macOS,
  each binding's unit tests, smoke tests and documented examples, then `build.yml`:
  natives for 6 platforms, every package, clean-install test of each package on 3 OSes.
- `release.yml` (tag `vX.Y.Z`): the same build, a GitHub Release, then PyPI, npm, NuGet,
  Maven Central, RubyGems and crates.io, one job each, skipping versions already published
  and registries without a secret. Run it by hand for a dry run.
- `docs.yml`: checks the site and deploys `site/` to GitHub Pages from `main`.

Release: `python packaging/version.py set 0.2.0`, merge, `git tag v0.2.0 && git push origin v0.2.0`.
Setup and secrets: `site/docs/releasing.html`.

## CLI

Full guide for people, scripts and AI agents: [docs/CLI.md](docs/CLI.md); `ifcnext describe` prints it as JSON.

```text
ifcnext [-f text|json|ndjson|csv] [--no-index] [-j N] <command>
  info      model.ifc                      header, schema, units, type histogram, index status
  validate  model.ifc                      syntax errors, duplicate ids, dangling refs (exit 1 if any)
  index     model.ifc                      save model.ifc.ifcx: later commands open instantly
  query     model.ifc '#12' IfcWall 'Ifc*Type'
  elements  model.ifc -t IfcDoor -w 'Pset_DoorCommon.FireRating?' -s id,name,storey -g storey
  tree      model.ifc
  props     model.ifc [--id N]
  convert   model.ifc out.{glb,obj,stl} [--include T,..] [--exclude T,..] [--no-openings] [--center]
  describe                                 machine-readable interface description
```

Defaults match IfcConvert. `IfcOpeningElement` and `IfcSpace` are excluded,
openings are subtracted, and GLB is written Y-up with one node per product.
Each node is named by its GlobalId and carries `{id, type, name}` extras.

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
and advanced breps (planar faces, plus cylindrical faces triangulated in
parameter space), triangulated and polygonal face sets (incl. `PnIndex` and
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
| T-junctions after booleans | Repaired, so results are watertight |
| Large coordinates (georeferenced models) | Booleans run in object space; `--center` on export |
| Out-of-range indices, dangling references, cyclic placements | Skipped or guarded, never panic |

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

The following parts of IfcOpenShell have no equivalent here:

* the Python API and editing (`ifcopenshell.api`)
* writing IFC
* the EXPRESS rule and where-rule validator
* BCF and IDS
* SVG, Collada, STEP, IGES and HDF5 output
* B-spline and other non-planar surfaces except cylinders (these fall back to
  planar triangulation)
* `IfcGridPlacement`
* IFC4.3 alignment geometry (`IfcCurveSegment`, sectioned solids)
* `IfcIndexedColourMap`

The BSP booleans are exact for typical walls and openings. For very complex
operands they may produce more triangles than OpenCASCADE would.
