# ifcnext vs IfcOpenShell vs IFClite

Measured on one machine with the scripts in [`bench/compare/`](compare/), on real models.
Every number is the median of fresh-process runs, and a speed is only compared when both
libraries gave the same answer (last column). Regenerate with `python bench/compare/report.py`.

- **Machine:** Windows 11, Intel64 Family 6 Model 186 Stepping 2, GenuineIntel, 14 cores / 20 threads, 64 GB RAM, NVMe SSD
- **Versions:** ifcnext 0.1.0 · IfcOpenShell 0.9.0.post1 (Python 3.12.7) · IFClite `@ifc-lite/sdk` 11.2.0, `@ifc-lite/geometry` 10.1.0, `@ifc-lite/create` 6.3.0 (Node v24.14.0)
- **Runs:** median of 3 (IfcOpenShell geometry: 1 run, it takes minutes)

| Model | Size | Entities | Kind |
|---|---:|---:|---|
| MyHouseRCP.ifc | 17.8 MB | 202,026 | Revit architecture sample |
| RME_basic_sample_project.ifc | 33.6 MB | 376,473 | Revit MEP sample (ducts, pipes, fittings) |
| synthetic_20000.ifc | 53.5 MB | 880,015 | generated: 20,000 cells, 40,000 openings (`cargo run --release --example gen`) |

The two Revit models are Autodesk Revit sample projects exported to IFC. They are not redistributed in this repository, so `bench/compare/` needs your own copies of them.

![benchmark](../docs/assets/benchmark.svg)

## In Python: ifcnext vs IfcOpenShell

Both from Python (`ifcopenshell` and the `ifcnext` Python SDK), time · peak private memory added by the task.

| Task | Model | IfcOpenShell | ifcnext | ifcnext is | Same answer |
|---|---|---:|---:|---:|:---:|
| Open + parse | MyHouseRCP.ifc | 544 ms · 89 MB | 19 ms · 8 MB | **29× faster** | yes |
| ↳ ifcnext 1 thread | | | 30 ms | | |
| Count 12 classes | MyHouseRCP.ifc | 538 ms · 89 MB | 15 ms · 8 MB | **37× faster** | yes |
| All properties of every element | MyHouseRCP.ifc | 573 ms · 89 MB | 18 ms · 8 MB | **32× faster** | yes, +2 predefined ¹ |
| Filtered query (container + property) | MyHouseRCP.ifc | 547 ms · 89 MB | 18 ms · 8 MB | **31× faster** | yes |
| Triangulate every product | MyHouseRCP.ifc | 47.26 s · 1,212 MB | 1.02 s · 36 MB | **46× faster** | yes (products) |
| ↳ ifcnext 1 thread | | | 1.14 s | | |
| ↳ ifcopenshell 1 thread | | | 50.83 s | | |
| Open + parse | RME_basic_sample_project.ifc | 1.27 s · 212 MB | 25 ms · 11 MB | **51× faster** | yes |
| ↳ ifcnext 1 thread | | | 59 ms | | |
| Count 12 classes | RME_basic_sample_project.ifc | 1.32 s · 212 MB | 24 ms · 11 MB | **55× faster** | yes |
| All properties of every element | RME_basic_sample_project.ifc | 5.01 s · 212 MB | 212 ms · 71 MB | **24× faster** | yes, +248 predefined ¹ |
| Filtered query (container + property) | RME_basic_sample_project.ifc | 2.00 s · 212 MB | 76 ms · 18 MB | **26× faster** | yes |
| Triangulate every product | RME_basic_sample_project.ifc | 25.17 s · 529 MB | 188 ms · 65 MB | **134× faster** | yes (products) |
| ↳ ifcnext 1 thread | | | 433 ms | | |
| ↳ ifcopenshell 1 thread | | | 62.92 s | | |
| Open + parse | synthetic_20000.ifc | 2.68 s · 374 MB | 41 ms · 29 MB | **66× faster** | yes |
| ↳ ifcnext 1 thread | | | 107 ms | | |
| Count 12 classes | synthetic_20000.ifc | 2.61 s · 374 MB | 41 ms · 29 MB | **63× faster** | yes |
| All properties of every element | synthetic_20000.ifc | 6.24 s · 373 MB | 531 ms · 60 MB | **12× faster** | yes |
| Filtered query (container + property) | synthetic_20000.ifc | 2.94 s · 373 MB | 164 ms · 37 MB | **18× faster** | yes |
| Triangulate every product | synthetic_20000.ifc | 140.51 s · 1,258 MB | 875 ms · 330 MB | **161× faster** | yes (products) |
| ↳ ifcnext 1 thread | | | 3.37 s | | |
| ↳ ifcopenshell 1 thread | | | 445.99 s | | |
| Write 20,000 walls with property sets | 20000 walls | 10.45 s · 115 MB | 516 ms · 3 MB | **20× faster** | yes |

## In Node.js: ifcnext vs IFClite

Both from Node.js (`@ifc-lite/sdk` headless + `@ifc-lite/geometry` + `@ifc-lite/create`, and the `ifcnext` Node SDK).

| Task | Model | IFClite | ifcnext | ifcnext is | Same answer |
|---|---|---:|---:|---:|:---:|
| Open + parse | MyHouseRCP.ifc | 930 ms · 74 MB | 15 ms · 2 MB | **63× faster** | yes |
| Count 12 classes | MyHouseRCP.ifc | 850 ms · 71 MB | 15 ms · 2 MB | **56× faster** | yes |
| All properties of every element | MyHouseRCP.ifc | 885 ms · 78 MB | 19 ms · 3 MB | **47× faster** | yes |
| Filtered query (container + property) | MyHouseRCP.ifc | 861 ms · 74 MB | 18 ms · 2 MB | **48× faster** | yes |
| Triangulate every product | MyHouseRCP.ifc | 963 ms · 221 MB | 1.02 s · - | 1.1× slower | yes (products) |
| Open + parse | RME_basic_sample_project.ifc | 1.71 s · 241 MB | 26 ms · 2 MB | **67× faster** | yes |
| Count 12 classes | RME_basic_sample_project.ifc | 1.80 s · 244 MB | 29 ms · 2 MB | **61× faster** | yes |
| All properties of every element | RME_basic_sample_project.ifc | 3.02 s · 272 MB | 171 ms · 15 MB | **18× faster** | yes |
| Filtered query (container + property) | RME_basic_sample_project.ifc | 2.27 s · 271 MB | 68 ms · 7 MB | **34× faster** | yes |
| Triangulate every product | RME_basic_sample_project.ifc | 3.26 s · 314 MB | 184 ms · - | **18× faster** | yes (products) |
| Open + parse | synthetic_20000.ifc | 3.63 s · 435 MB | 49 ms · 2 MB | **74× faster** | yes |
| Count 12 classes | synthetic_20000.ifc | 4.04 s · 421 MB | 38 ms · 2 MB | **106× faster** | yes |
| All properties of every element | synthetic_20000.ifc | 4.22 s · 426 MB | 330 ms · 10 MB | **13× faster** | yes |
| Filtered query (container + property) | synthetic_20000.ifc | 3.86 s · 414 MB | 133 ms · 15 MB | **29× faster** | yes |
| Triangulate every product | synthetic_20000.ifc | 81.14 s · 1,396 MB | 878 ms · - | **92× faster** | no: 60,000 vs 80,000 products ² |
| Write 20,000 walls with property sets | 20000 walls | 1.02 s · 291 MB | 358 ms · 5 MB | **2.9× faster** | yes |

## How each task is done

| Task | IfcOpenShell | IFClite | ifcnext |
|---|---|---|---|
| Open + parse | `ifcopenshell.open` | `openModel(bytes)` (file read included) | `ifcnext.open(path).info()` |
| Count | `by_type(cls, include_subtypes=False)` | `query().byType(cls)`, exact class kept | `count(types=[cls])` |
| Properties | `util.element.get_psets` (occurrence + type, quantities) | `properties` + `quantities` + `typeProperties` | `elements(select=['props'])` |
| Query | `get_container` + `get_psets` | `containedIn` + `property` | `elements(where=['container=…', 'Pset.Prop?'])` |
| Geometry | `geom.iterator`, world coords, all cores (and 1) | `GeometryProcessor.process` (WASM) | `ifcnext convert` to GLB, all cores (and `-j 1`) |
| Write | low-level `create_entity` (the fast path) + `write` | `IfcCreator.addIfcWall` + `addIfcPropertySet` + `toIfc` | writer `element` op with an extrusion and a pset |

## Notes on the answers

- ¹ **Properties:** IfcOpenShell also returns the attributes of predefined property sets
  (`IfcDoorPanelProperties`: `PanelOperation`, `PanelPosition`) as properties. ifcnext and IFClite list
  only `IfcPropertySet` and `IfcElementQuantity` values. Checked per element: every difference
  (2 on MyHouseRCP, 248 = 124 doors × 2 on RME) is one of these; all other properties are identical.
- **Geometry:** IFClite also meshes `IfcOpeningElement`s; they are left out of its product and
  triangle counts (its time includes them). On the real models the three then triangulate the same products; triangle
  counts differ by design (different boolean kernels and curve segmentation), so only the product
  count is compared. ifcnext geometry time includes writing the GLB file; the others keep meshes in memory.
  ifcnext geometry memory is that of the `ifcnext` process (measured from Python; the Node harness
  does not measure the child process, hence "-").
- ² **Synthetic model, IFClite:** it produced no mesh for any of the 20,000 `IfcSlab`s (walls, columns and
  furniture: 20,000 each). Those slabs are extruded downward (`IfcExtrudedAreaSolid` with
  `ExtrudedDirection (0,0,-1)`), which is valid IFC; IfcOpenShell and ifcnext mesh all 80,000 products.
- **Write:** each library reads the files written by the others (cross-read in the JSON results).
- **Memory** is the peak private memory added by the task, on top of the loaded runtime.

## Features

From each project's documentation (December 2026) and, where marked, from these measurements.

| | IfcOpenShell | IFClite | ifcnext |
|---|---|---|---|
| **Core language** | C++ (OpenCASCADE / CGAL) | Rust → WASM + TypeScript | Rust (no geometry library) |
| **Use it from** | Python, C++ | JavaScript / TypeScript (browser, Node), Rust crates, Python geometry wheel | **12 languages** on one C ABI: Python, JS/TS, C#, Java, Kotlin, Go, Rust, C, C++, Swift, Ruby, PHP |
| **Schemas** | IFC2X3, IFC4, IFC4X3 (+ any EXPRESS) | IFC2X3, IFC4, IFC4X3, IFC5 (IFCX) | IFC2X3, IFC4, IFC4X3 (schema-agnostic reader) |
| **Files larger than RAM** | no (whole model in memory) | desktop / native path for 500 MB+ | **yes**: memory-mapped, saved index, tested on 35 GB |
| **Query by type / storey / property** | yes (`ifcopenshell.util`, selectors) | yes (query builder, SQL via DuckDB) | yes (filters, group, sum) |
| **Predefined property sets** (`IfcDoorPanelProperties`, ...) | yes | no (measured) | no (measured) |
| **Geometry** | OpenCASCADE / CGAL kernels | exact-arithmetic CSG | own kernel, BSP booleans, parallel |
| **Geometry export** | OBJ, glTF, DAE, STEP, IGES, SVG, XML, HDF5 | glTF/GLB, OBJ, IFC, Parquet, IFCX, USD, 3dm, CityJSON, ... | GLB, OBJ, STL |
| **2D drawings** | yes (SVG plans / sections) | yes (`@ifc-lite/drawing-2d`) | no (planned) |
| **Create new IFC** | yes (full schema, `ifcopenshell.api`) | yes (`@ifc-lite/create`, 29 element types) | yes (writer: elements from meshes / extrusions, psets, quantities) |
| **Edit an existing IFC** | yes (full) | yes (properties, attributes) | yes (attributes, properties, quantities, deleting elements, adding elements to existing storeys; out-of-core, untouched entities copied byte for byte) |
| **Validation** | EXPRESS rules, where-rules | structural checks, IDS | syntax, duplicate ids, dangling references |
| **IDS / BCF / clash / diff / merge** | yes (IfcTester, bcf, IfcClash, IfcDiff, IfcPatch) | yes | no |
| **CLI** | IfcConvert, ifcpatch, ... | `ifc-lite` (40+ commands) | `ifcnext` (info, validate, elements, props, convert, write) |
| **HTTP API** | no | yes (server) | yes (`ifcnext serve`, token auth) |
| **MCP server for AI agents** | no official one | yes | yes |
| **Viewer** | Blender add-on (Bonsai) | WebGPU browser viewer | no (exports GLB) |
| **License** | LGPL-3.0 | MPL-2.0 | LGPL-3.0-or-later |

In short: **IfcOpenShell** is the most complete toolkit (editing, validation, drawings, every schema);
**IFClite** is the most complete for the web (viewer, browser-first SDK, many exports);
**ifcnext** focuses on speed, very large files and reaching every language and AI agent
through one small C ABI; it edits attributes, properties and quantities, deletes and adds elements, but does not validate IDS or draw plans.
