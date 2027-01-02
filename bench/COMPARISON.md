# ifcnext vs IfcOpenShell vs IFClite vs web-ifc

Measured with the scripts in [`bench/compare/`](compare/), on real models. Every number is the median of
fresh-process runs, and the answers are compared, not only the times. Regenerate with `python bench/compare/report.py`.

## On public models, with web-ifc

The same tasks on six files that everybody can download, with [web-ifc](https://github.com/ThatOpen/engine_web-ifc)
as a fourth library: the C++ and WASM engine below the That Open viewers. `rac_advanced_sample_project.ifc` is the
Revit sample project of Autodesk, and `dental_clinic.ifc` and `duplex.ifc` come from Revit too. This is another machine
than that of the tables below, and newer versions: compare the libraries within one table, not the tables.

- **Machine:** cloud Linux, 4 cores, 16 GB RAM
- **Versions:** ifcnext 0.10.0 (`dev` at 1a52b74) · IfcOpenShell 0.9.0.post1 (Python 3.13.18) · web-ifc 0.0.81 · IFClite `@ifc-lite/sdk` 16.0.0, `@ifc-lite/geometry` 12.1.4, `@ifc-lite/create` 12.0.0 (Node v22.24.0)
- **Runs:** median of 5, each in a fresh process that parses the file; ifcnext may not save an index (IfcOpenShell geometry: 1 run)
- **Time of ifcnext:** the slower one of its Python and Node.js runs. **ifcnext is:** against the fastest of the other three

![benchmark on a public model](../docs/assets/benchmark-public.svg)

| Task | Model | IfcOpenShell | IFClite | web-ifc | ifcnext | ifcnext is |
|---|---|---:|---:|---:|---:|---:|
| Open + parse | duplex.ifc | 57 ms | 159 ms | 41 ms | 6 ms | **7.0× faster** |
| Count 12 classes | duplex.ifc | 59 ms | 164 ms | 45 ms | 7 ms | **6.8× faster** |
| All properties of every element | duplex.ifc | 116 ms | 247 ms | 148 ms | 16 ms<br>12,030 properties | **7.2× faster** |
| Filtered query (container + property) | duplex.ifc | 63 ms | 179 ms | 130 ms | 8 ms | **7.9× faster** |
| Triangulate every product | duplex.ifc | 1.15 s | 351 ms | 229 ms | 25 ms<br>215 products | **9.1× faster** |
| Open + parse | C20-Institute-Var-2.ifc | 239 ms | 384 ms | 140 ms | 13 ms | **10× faster** |
| Count 12 classes | C20-Institute-Var-2.ifc | 239 ms | 401 ms | 134 ms | 15 ms | **9.2× faster** |
| All properties of every element | C20-Institute-Var-2.ifc | 503 ms | 794 ms | 732 ms | 70 ms<br>69,100 properties | **7.2× faster** |
| Filtered query (container + property) | C20-Institute-Var-2.ifc | 308 ms | 467 ms | 745 ms | 24 ms | **13× faster** |
| Triangulate every product | C20-Institute-Var-2.ifc | 4.76 s | 1.26 s<br>712 products | 682 ms | 64 ms<br>702 products | **11× faster** |
| Open + parse | dental_clinic.ifc | 262 ms | 570 ms | 184 ms | 15 ms | **12× faster** |
| Count 12 classes | dental_clinic.ifc | 258 ms | 646 ms | 173 ms | 18 ms | **9.8× faster** |
| All properties of every element | dental_clinic.ifc | 936 ms | 1.49 s | 892 ms | 125 ms<br>147,593 properties | **7.1× faster** |
| Filtered query (container + property) | dental_clinic.ifc | 468 ms | 856 ms | 713 ms | 42 ms | **11× faster** |
| Triangulate every product | dental_clinic.ifc | 8.69 s | 1.22 s | 652 ms | 84 ms<br>2,586 products | **7.7× faster** |
| Open + parse | rac_advanced_sample_project.ifc | 1.31 s | 1.31 s | 655 ms | 40 ms | **16× faster** |
| Count 12 classes | rac_advanced_sample_project.ifc | 1.62 s | 1.49 s | 527 ms | 38 ms | **14× faster** |
| All properties of every element | rac_advanced_sample_project.ifc | 1.82 s | 1.75 s | 1.25 s | 90 ms<br>20,883 properties | **14× faster** |
| Filtered query (container + property) | rac_advanced_sample_project.ifc | 1.93 s | 1.72 s | 991 ms | 65 ms | **15× faster** |
| Triangulate every product | rac_advanced_sample_project.ifc | 36.86 s | 2.15 s | 1.36 s | 280 ms<br>5,474 products | **4.8× faster** |
| Open + parse | schependomlaan.ifc | 1.17 s | 1.21 s | 809 ms | 34 ms | **24× faster** |
| Count 12 classes | schependomlaan.ifc | 1.17 s | 1.23 s | 615 ms | 35 ms | **17× faster** |
| All properties of every element | schependomlaan.ifc | 2.17 s | 2.55 s | 3.09 s | 227 ms<br>291,675 properties | **9.6× faster** |
| Filtered query (container + property) | schependomlaan.ifc | 1.28 s | 1.48 s | 2.90 s | 68 ms | **19× faster** |
| Triangulate every product | schependomlaan.ifc | 12.13 s<br>3,569 products | 1.38 s | 1.07 s | 145 ms<br>3,504 products | **7.4× faster** |
| Open + parse | ISSUE_068_ARK_NUS_skolebygg.ifc | 2.25 s | 1.60 s | 744 ms | 48 ms | **15× faster** |
| Count 12 classes | ISSUE_068_ARK_NUS_skolebygg.ifc | 2.14 s | 1.51 s | 692 ms | 43 ms | **16× faster** |
| All properties of every element | ISSUE_068_ARK_NUS_skolebygg.ifc | 3.52 s | 2.53 s | 2.43 s | 230 ms<br>223,795 properties | **11× faster** |
| Filtered query (container + property) | ISSUE_068_ARK_NUS_skolebygg.ifc | 1.98 s | 1.67 s | 2.30 s | 85 ms | **20× faster** |
| Triangulate every product | ISSUE_068_ARK_NUS_skolebygg.ifc | 87.54 s | 4.04 s | 3.70 s | 272 ms<br>4,459 products | **14× faster** |
| Write 20,000 walls with property sets | 20000 walls | 6.07 s | 664 ms | 5.63 s | 656 ms | as fast |

Where nothing is said, all answers are the same. Peak memory added by the task:

| Triangulate every product | IfcOpenShell | IFClite | web-ifc | ifcnext |
|---|---:|---:|---:|---:|
| duplex.ifc | 62 MB | 67 MB | 87 MB | 15 MB |
| C20-Institute-Var-2.ifc | 131 MB | 101 MB | 97 MB | 30 MB |
| dental_clinic.ifc | 326 MB | 159 MB | 111 MB | 42 MB |
| rac_advanced_sample_project.ifc | 2,361 MB | 319 MB | 216 MB | 113 MB |
| schependomlaan.ifc | 551 MB | 264 MB | 235 MB | 93 MB |
| ISSUE_068_ARK_NUS_skolebygg.ifc | 1,113 MB | 528 MB | 273 MB | 158 MB |

- **web-ifc** runs on one thread in Node.js, and so does IFClite; ifcnext and IfcOpenShell use all cores for geometry.
  With one thread, `ifcnext convert` takes 29 ms (duplex.ifc), 103 ms (C20-Institute-Var-2.ifc), 156 ms (dental_clinic.ifc), 379 ms (rac_advanced_sample_project.ifc), 398 ms (schependomlaan.ifc), 633 ms (ISSUE_068_ARK_NUS_skolebygg.ifc).
- web-ifc is an engine without calls for property sets of many elements or for filters. `node_compare.mjs` walks the relations once
  with `GetLine`, which is much faster than `properties.getPropertySets` for each element.
- Products that differ: IfcOpenShell also counts 65 of schependomlaan.ifc for which it returns no triangle, and IFClite also
  meshes 10 element types of C20-Institute-Var-2.ifc (`IfcWallType`, `IfcDoorType`, ...). All other counts are equal.
- Compiling the WASM module of web-ifc and loading the packages is not timed.

To repeat it:

```sh
cd bench/compare && npm install --ignore-scripts && python fetch_models.py
python compare.py --plans-only --models models/*.ifc --out plans.json
python compare.py --models models/*.ifc --tasks open,count,props,query,geometry,write --repeat 5 --out results-public.json
node node_compare.mjs --plans plans.json --repeat 5 --out results-node-public.json
python report.py
```

## On Revit models, with IfcOpenShell and IFClite

Older numbers, of ifcnext 0.1.0, from a desktop with 20 threads. The two Revit models are not public, so they
were not measured again with the versions above.

- **Machine:** Windows 11, Intel64 Family 6 Model 186 Stepping 2, GenuineIntel, 14 cores / 20 threads, 64 GB RAM, NVMe SSD
- **Versions:** ifcnext 0.1.0 · IfcOpenShell 0.9.0.post1 (Python 3.12.7) · IFClite `@ifc-lite/sdk` 11.2.0, `@ifc-lite/geometry` 10.1.0, `@ifc-lite/create` 6.3.0 (Node v24.14.0)
- **Runs:** median of 3 (IfcOpenShell geometry: 1 run, it takes minutes)
- **Sessions:** the times of IfcOpenShell and IFClite varied by up to 3× from one session to another on this machine, while those of ifcnext did not, so each of their numbers is their fastest over 3 (IfcOpenShell) and 2 (IFClite) sessions. That favours them: the ratios are the smallest measured. Their 2026-12-08 session measured a synthetic_20000.ifc made by an earlier generator (880,015 entities, the same products and triangles); the answers compared are those on the file above.

| Model | Size | Entities | Kind |
|---|---:|---:|---|
| MyHouseRCP.ifc | 17.8 MB | 202,026 | Revit architecture sample |
| RME_basic_sample_project.ifc | 33.6 MB | 376,473 | Revit MEP sample (ducts, pipes, fittings) |
| synthetic_20000.ifc | 54.2 MB | 920,015 | generated: 20,000 cells, 40,000 openings (`cargo run --release --example gen`) |

The two Revit models are Autodesk Revit sample projects exported to IFC. They are not redistributed in this repository, so `bench/compare/` needs your own copies of them.

![benchmark](../docs/assets/benchmark.svg)

### In Python: ifcnext vs IfcOpenShell

Both from Python (`ifcopenshell` and the `ifcnext` Python SDK), time · peak private memory added by the task.

| Task | Model | IfcOpenShell | ifcnext | ifcnext is | Same answer |
|---|---|---:|---:|---:|:---:|
| Open + parse | MyHouseRCP.ifc | 516 ms · 89 MB | 13 ms · 8 MB | **39× faster** | yes |
| ↳ ifcnext 1 thread | | | 25 ms | | |
| Count 12 classes | MyHouseRCP.ifc | 503 ms · 89 MB | 13 ms · 8 MB | **37× faster** | yes |
| All properties of every element | MyHouseRCP.ifc | 474 ms · 89 MB | 19 ms · 8 MB | **25× faster** | yes, +2 predefined ¹ |
| Filtered query (container + property) | MyHouseRCP.ifc | 487 ms · 89 MB | 23 ms · 8 MB | **21× faster** | yes |
| Triangulate every product | MyHouseRCP.ifc | 47.26 s · 1,212 MB | 246 ms · 35 MB | **192× faster** | yes (products) |
| ↳ ifcnext 1 thread | | | 248 ms | | |
| ↳ ifcopenshell 1 thread | | | 47.18 s | | |
| Open + parse | RME_basic_sample_project.ifc | 1.24 s · 212 MB | 24 ms · 11 MB | **51× faster** | yes |
| ↳ ifcnext 1 thread | | | 53 ms | | |
| Count 12 classes | RME_basic_sample_project.ifc | 1.22 s · 212 MB | 23 ms · 11 MB | **52× faster** | yes |
| All properties of every element | RME_basic_sample_project.ifc | 4.74 s · 212 MB | 208 ms · 74 MB | **23× faster** | yes, +248 predefined ¹ |
| Filtered query (container + property) | RME_basic_sample_project.ifc | 1.90 s · 212 MB | 67 ms · 18 MB | **28× faster** | yes |
| Triangulate every product | RME_basic_sample_project.ifc | 25.17 s · 529 MB | 159 ms · 67 MB | **158× faster** | yes (products) |
| ↳ ifcnext 1 thread | | | 293 ms | | |
| ↳ ifcopenshell 1 thread | | | 62.92 s | | |
| Open + parse | synthetic_20000.ifc | 2.60 s · 377 MB | 41 ms · 29 MB | **64× faster** | yes |
| ↳ ifcnext 1 thread | | | 102 ms | | |
| Count 12 classes | synthetic_20000.ifc | 2.39 s · 377 MB | 36 ms · 28 MB | **66× faster** | yes |
| All properties of every element | synthetic_20000.ifc | 5.83 s · 377 MB | 519 ms · 61 MB | **11× faster** | yes |
| Filtered query (container + property) | synthetic_20000.ifc | 2.65 s · 377 MB | 164 ms · 37 MB | **16× faster** | yes |
| Triangulate every product | synthetic_20000.ifc | 140.51 s · 1,258 MB | 591 ms · 327 MB | **238× faster** | yes (products) |
| ↳ ifcnext 1 thread | | | 1.72 s | | |
| ↳ ifcopenshell 1 thread | | | 445.99 s | | |
| Write 20,000 walls with property sets | 20000 walls | 9.50 s · 115 MB | 551 ms · 12 MB | **17× faster** | yes |

### In Node.js: ifcnext vs IFClite

Both from Node.js (`@ifc-lite/sdk` headless + `@ifc-lite/geometry` + `@ifc-lite/create`, and the `ifcnext` Node SDK).

| Task | Model | IFClite | ifcnext | ifcnext is | Same answer |
|---|---|---:|---:|---:|:---:|
| Open + parse | MyHouseRCP.ifc | 739 ms · 69 MB | 14 ms · 2 MB | **53× faster** | yes |
| Count 12 classes | MyHouseRCP.ifc | 742 ms · 65 MB | 15 ms · 2 MB | **51× faster** | yes |
| All properties of every element | MyHouseRCP.ifc | 772 ms · 78 MB | 18 ms · 3 MB | **44× faster** | yes |
| Filtered query (container + property) | MyHouseRCP.ifc | 676 ms · 73 MB | 16 ms · 3 MB | **43× faster** | yes |
| Triangulate every product | MyHouseRCP.ifc | 963 ms · 221 MB | 235 ms · - | **4.1× faster** | yes (products) |
| Open + parse | RME_basic_sample_project.ifc | 1.71 s · 241 MB | 23 ms · 2 MB | **74× faster** | yes |
| Count 12 classes | RME_basic_sample_project.ifc | 1.80 s · 244 MB | 35 ms · 2 MB | **52× faster** | yes |
| All properties of every element | RME_basic_sample_project.ifc | 3.02 s · 272 MB | 178 ms · 15 MB | **17× faster** | yes |
| Filtered query (container + property) | RME_basic_sample_project.ifc | 2.27 s · 271 MB | 70 ms · 8 MB | **33× faster** | yes |
| Triangulate every product | RME_basic_sample_project.ifc | 3.26 s · 314 MB | 160 ms · - | **20× faster** | yes (products) |
| Open + parse | synthetic_20000.ifc | 3.63 s · 435 MB | 36 ms · 3 MB | **101× faster** | yes |
| Count 12 classes | synthetic_20000.ifc | 4.04 s · 421 MB | 38 ms · 3 MB | **106× faster** | yes |
| All properties of every element | synthetic_20000.ifc | 4.22 s · 426 MB | 320 ms · 10 MB | **13× faster** | yes |
| Filtered query (container + property) | synthetic_20000.ifc | 3.86 s · 414 MB | 126 ms · 16 MB | **31× faster** | yes |
| Triangulate every product | synthetic_20000.ifc | 81.14 s · 1,396 MB | 581 ms · - | **140× faster** | no: 60,000 vs 80,000 products ² |
| Write 20,000 walls with property sets | 20000 walls | 969 ms · 289 MB | 413 ms · 7 MB | **2.3× faster** | yes |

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
- ² **Synthetic model, IFClite:** the file measured here was not valid STEP: the generator wrote the direction
  of the 20,000 `IfcSlab` extrusions inline instead of as an entity of its own. IfcOpenShell and ifcnext read it
  all the same; IFClite left those slabs out. The generator is fixed (2026-12-20), and on the corrected file
  IFClite meshes all 80,000 products, with the same 4,240,000 triangles as ifcnext. The times in this row
  are still those of the old file.
- **Write:** each library reads the files written by the others (cross-read in the JSON results).
- **Memory** is the peak private memory added by the task, on top of the loaded runtime.

## Features

From each project's documentation (December 2026) and, where marked, from these measurements.

| | IfcOpenShell | IFClite | web-ifc | ifcnext |
|---|---|---|---|---|
| **Core language** | C++ (OpenCASCADE / CGAL) | Rust → WASM + TypeScript | C++ → WASM + TypeScript | Rust (no geometry library) |
| **Use it from** | Python, C++ | JavaScript / TypeScript (browser, Node), Rust crates, Python geometry wheel | JavaScript / TypeScript (browser, Node), C++ | **12 languages** on one C ABI: Python, JS/TS, C#, Java, Kotlin, Go, Rust, C, C++, Swift, Ruby, PHP |
| **Schemas** | IFC2X3, IFC4, IFC4X3 (+ any EXPRESS) | IFC2X3, IFC4, IFC4X3, IFC5 (IFCX) | IFC2X3, IFC4, IFC4X3 | IFC2X3, IFC4, IFC4X3 (schema-agnostic reader) |
| **Files larger than RAM** | no (whole model in memory) | desktop / native path for 500 MB+ | no (whole model in memory) | **yes**: memory-mapped, saved index, tested on 35 GB |
| **Query by type / storey / property** | yes (`ifcopenshell.util`, selectors) | yes (query builder, SQL via DuckDB) | by type and by id; `properties` helper for the spatial tree and the sets of one element | yes (filters, group, sum) |
| **Predefined property sets** (`IfcDoorPanelProperties`, ...) | yes | yes (measured) | as raw entities (measured) | yes (measured) |
| **Geometry** | OpenCASCADE / CGAL kernels | exact-arithmetic CSG | own C++ kernel, one thread in Node.js (a multi-threaded WASM build for browsers) | own kernel, BSP booleans, parallel |
| **Geometry export** | OBJ, glTF, DAE, STEP, IGES, SVG, XML, HDF5 | glTF/GLB, OBJ, IFC, Parquet, IFCX, USD, 3dm, CityJSON, ... | none built in (meshes in memory) | GLB, glTF, OBJ, STL, USD |
| **2D drawings** | yes (SVG plans / sections) | yes (`@ifc-lite/drawing-2d`) | no | no (planned) |
| **Create new IFC** | yes (full schema, `ifcopenshell.api`) | yes (`@ifc-lite/create`, 29 element types) | yes, entity by entity (`WriteLine`) | yes (writer: elements from meshes / extrusions, psets, quantities) |
| **Edit an existing IFC** | yes (full) | yes (properties, attributes) | yes, entity by entity | yes (attributes, properties, quantities, deleting elements, adding elements to existing storeys; out-of-core, untouched entities copied byte for byte) |
| **Validation** | EXPRESS rules, where-rules | structural checks, IDS | no | syntax, duplicate ids, dangling references, schema and WHERE rules (IFC4, IFC4X3), IDS 1.0, own rules |
| **IDS / BCF / clash / diff / merge** | yes (IfcTester, bcf, IfcClash, IfcDiff, IfcPatch) | yes | no | IDS, clash (hard, clearance, duplicates), merge; no BCF or diff |
| **CLI** | IfcConvert, ifcpatch, ... | `ifc-lite` (40+ commands) | no | `ifcnext` (info, validate, query, elements, tree, props, convert, clash, write, create, edit, merge, serve, mcp) |
| **HTTP API** | no | yes (server) | no | yes (`ifcnext serve`, token auth) |
| **MCP server for AI agents** | no official one | yes | no | yes |
| **Viewer** | Blender add-on (Bonsai) | WebGPU browser viewer | That Open viewers, built on it | WebGL browser viewer (`bindings/web`, WASM) |
| **License** | LGPL-3.0 | MPL-2.0 | MPL-2.0 | LGPL-3.0-or-later |

In short: **IfcOpenShell** is the most complete toolkit (editing, validation, drawings, every schema);
**IFClite** is the most complete for the web (viewer, browser-first SDK, many exports);
**web-ifc** is the lean engine of the That Open viewers in the browser;
**ifcnext** focuses on speed, very large files and reaching every language and AI agent
through one small C ABI; it edits attributes, properties and quantities, deletes and adds elements, checks IDS and finds clashes, but does not draw plans or handle BCF.
