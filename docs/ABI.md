# ifcnext ABI and operation protocol

One native library (`ifcnext.dll` / `libifcnext.so` / `libifcnext.dylib`, built from
`crates/ifcnext-ffi`) exposes **9 frozen C functions** (`crates/ifcnext-ffi/include/ifcnext.h`).
Every feature is a JSON *operation*. Language bindings are thin: they marshal
strings and buffers and never need to change when operations are added.

```
binding (Python, C#, Java, Go, ...)  ──JSON request──▶  ifcnext_call / ifcnext_stream
                                     ◀─JSON + binary──  (ops registry in Rust)
```

## Functions

| Function | Purpose |
|---|---|
| `ifcnext_abi_version()` | Must equal `IFCNEXT_ABI_VERSION` (1); check at load |
| `ifcnext_new(req, &h, &json)` | Create an object: `{"op":"open","path":...}`, `{"op":"writer.new",...}` |
| `ifcnext_call(h, req, in, len, &json, &bin)` | One operation; `h` may be NULL for stateless ops |
| `ifcnext_stream(h, req, in, len, &s, &json)` | Start a lazy record stream |
| `ifcnext_next(s, &json, &bin)` | `0` record, `1` end, `<0` error |
| `ifcnext_stream_close(s)`, `ifcnext_close(h)` | Release; a stream keeps its object alive |
| `ifcnext_free(bytes)` | Release every returned buffer |

## Conventions

- Request: UTF-8 JSON object with `"op"`. Unknown fields are ignored.
- Response: UTF-8 JSON; bulk data (vertices, indices, GLB, Arrow) goes in the
  binary buffer, described by the JSON (`{"bin": {"layout": ..., "offsets": ...}}`).
- Errors: status `-1` and `{"error":{"code":"...","message":"..."}}`. Codes:
  `bad_request`, `unknown_op`, `not_implemented`, `ifc`, `io`, `panic` (`-2`).
- Panics never cross the boundary.
- Threads: read operations on one handle may run concurrently; one stream per thread.
- Stateless discovery: `{"op":"version"}` lists the ABI version and all operations,
  so bindings and agents can feature-detect.

## Operations (v1)

| Object | Operation | Kind | Notes |
|---|---|---|---|
| — | `version` | call | ABI version, crate version, operation lists |
| model | `open` | new | `{"path"}` |
| model | `info` | call | schema, entity count, bytes, per-type counts |
| model | `get` | call | `{"ids":[1,2]}` → array of entity records |
| model | `entities` | stream | `{"type"?}` → one record per entity |
| model | `count` | call | `{"types"?,"where"?}` → `{"count":n}` (index only when no filters) |
| model | `group` | call | `{"types"?,"where"?,"by":[..],"sum"?:[..]}` → rows of keys, count, sums |
| model | `elements` | stream | `{"types"?,"where"?,"select"?,"limit"?}` → flat object records (see docs/CLI.md) |
| writer | `writer.new` | new | planned: schema, units, project/site/building/storey |
| writer | `writer.*` | call | planned: add products with meshes/extrusions (binary input), psets, materials, `writer.save` |

Entity record: `{"id":12,"type":"IFCWALL","args":[...]}`. References are strings `"#12"`.

The CLI exposes the same operations (`ifcnext ... --json`/NDJSON), so agents can
use either the CLI or a binding with identical data shapes.

## Ownership of the source tree

| Area | Path |
|---|---|
| ABI + registry | `crates/ifcnext-ffi/src/lib.rs`, `ops/mod.rs` |
| Model ops | `crates/ifcnext-ffi/src/ops/model.rs` |
| Writer ops | `crates/ifcnext-ffi/src/ops/write.rs` |
| Bindings | `bindings/<language>/` |
| Host exporters | `exporters/<host>/` |

## Writer

A writer object streams an IFC4 (default) or IFC2X3 file to disk: every
operation writes its entities immediately, so memory stays bounded no matter
how large the export is (the writer keeps 8 bytes per element for the
relationships written by `finish`). Implementation: `crates/ifcnext-write`
(also usable directly from Rust); ops: `crates/ifcnext-ffi/src/ops/write.rs`.
Host exporters in any language use it through these operations
(`exporters/<host>/`); `ifcnext write` (docs/CLI.md) drives the same
operations from glTF / OBJ files. This section supersedes the "planned"
writer rows in the table above.

```
h = ifcnext_new({"op":"writer.new","path":"out.ifc","schema":"IFC4","units":"mm","project":"P"})
ifcnext_call(h, {"op":"storey","name":"Level 1","elevation":0})                  → {"id":28}
ifcnext_call(h, {"op":"material","name":"Concrete","color":[0.6,0.6,0.6]})        → {"id":33}
ifcnext_call(h, {"op":"mesh","vertices":8,"triangles":12}, <binary>)              → {"item":40}
ifcnext_call(h, {"op":"element","class":"IfcWall","name":"W1","storey":"Level 1",
                 "items":[40],"material":"Concrete","psets":{"Pset_WallCommon":{"IsExternal":true}}})
                                                                                   → {"id":45,"guid":"..."}
ifcnext_call(h, {"op":"finish"})                                                   → summary
ifcnext_close(h)   // also finishes the file if `finish` was not called
```

| Operation | Kind | Request | Reply |
|---|---|---|---|
| `writer.new` | new | `path`, `schema`? (`IFC4`, `IFC2X3`), `units`? (`m` default, `cm`, `mm`, `ft`, `in`), `project`?, `site`?, `building`?, `author`?, `organization`?, `application`?, `application_version`?, `timestamp`? (Unix s), `seed`? (reproducible GlobalIds), `project_key`? | `{"kind":"writer","path","schema","ops"}` |
| `storey` | call | `name`, `elevation`?, `long_name`?, `guid`?, `key`?, `psets`? | `{"id"}`; the same name returns the existing storey |
| `material` | call | `name`, `color`?, `category`? | `{"id"}`; the same name returns the existing material |
| `type` | call | `class` (`IfcWall` or `IfcWallType`), `name`?, `predefined_type`?, `element_type`?, `tag`?, `material`?, `psets`?, `guid`?, `key`? | `{"id"}` |
| `mesh` | call | binary: `vertices`, `triangles`, `float`? (`f64` default, `f32`), `offset`?; or JSON `positions`, `indices`; `color`? | `{"item"}` |
| `extrusion` | call | `profile`, `depth`, `position`?, `direction`?, `color`? | `{"item"}` |
| `element` | call | `class`, `name`?, `description`?, `object_type`?, `tag`?, `predefined_type`?, `long_name`? (spaces), `guid`? / `key`?, `storey`?, `placement`?, `items`?, `mesh`?, `meshes`?, `extrusion`?, `extrusions`?, `type`?, `material`?, `color`?, `overall_height`?, `overall_width`?, `psets`?, `quantities`? | `{"id","guid"}` |
| `opening` | call | `host` (element id), geometry as for `element` (world coordinates), `name`?, `guid`? / `key`?, `fill`? (an element id, or an element request that is created and placed in the opening) | `{"id","guid","fill"?}` |
| `wall` | call | `start` [x,y], `end` [x,y], `thickness`, `height`, `base`?, `external`?, `load_bearing`?, `extend_start`?, `extend_end`?, `openings`? (below), plus any `element` field | `{"id","guid","openings":[{"id","fill"?}]}` |
| `slab` | call | `rect` [x0,y0,x1,y1] or `outline` [[x,y],..], `thickness`, `elevation`? (top, default 0), `holes`?, `class`? (`IfcSlab`, `IfcRoof`, `IfcCovering`, ...) | as `element` |
| `space` | call | `rect` or `outline`, `height`, `base`?, `name` (number), `long_name`? | as `element` |
| `column` | call | `at` [x,y], `height`, `width` + `depth`? or `diameter`, `rotation`? (degrees), `base`? | as `element` |
| `beam` | call | `start` [x,y,z], `end` [x,y,z], `width`, `height`, `justify`? (`center`, `top`, `bottom`) | as `element` |
| `box` | call | `class` (`IfcFurniture`, `IfcSanitaryTerminal`, ...), `min` [x,y,z], `max` [x,y,z] | as `element` |
| `pset` | call | `element` (id, storey name, `"project"`, `"site"`, `"building"`), `name`, and `properties` or `quantities` | `{"id"}` (`null` when empty) |
| `status` | call | | `{"finished","entities"}` |
| `finish` | call | | `{"entities","elements","spaces","storeys","types","materials","items","triangles","psets","openings","warnings"}`; later operations fail |
| `create` | static | `path`, `ops` (the operations above, in order), `overwrite`?, and any `writer.new` option | `{"summary","results","path"}` |

Values and conventions:

- **Units.** Coordinates and lengths are in `units`; areas m², volumes m³, weights kg.
- **References.** `storey`, `material` and `type` take the returned id or the name.
  `items` are ids from `mesh` / `extrusion`; one item may be shared by several elements.
- **Binary meshes.** Little-endian; `vertices`×3 floats followed by `triangles`×3 `u32`
  (0-based) starting at byte `offset`. In `element`, `mesh` (one) or `meshes` (several)
  read the input buffer back to back unless each gives its own `offset`. Degenerate
  triangles are dropped; unused vertices are removed. IFC4 writes
  `IfcTriangulatedFaceSet` (`Closed` computed from the edges); IFC2X3 writes
  `IfcFacetedBrep` for closed meshes and `IfcShellBasedSurfaceModel` otherwise.
- **Placement.** `{"origin":[x,y,z],"x_axis":[..],"z_axis":[..]}` or a rigid 16-number
  column-major matrix (`{"matrix":[..]}` or the bare array). Geometry is in the
  placement's coordinates; the identity (default) means world coordinates. Scale and
  mirroring must be baked into meshes. Elements are placed relative to their storey.
- **Profiles.** `{"type":"rectangle","x","y"}` and `{"type":"circle","radius"}` are
  centred on the `position` origin; `{"type":"polygon","points":[[x,y],..],"holes"?:[..]}`.
  `direction` defaults to +Z of `position`.
- **Colours.** `[r,g,b]` / `[r,g,b,a]` in 0..1 or `"#RRGGBB"` / `"#RRGGBBAA"`. Item colour
  wins, then the element `color`, then the colour of its `material`.
- **GlobalIds.** `guid` (22-char IFC form or a UUID) is used as is; `key` (any stable host
  id, e.g. a Revit UniqueId) gives the same GlobalId on every export; otherwise random.
- **Classes.** Wall, curtain wall, slab, beam, column, member, plate, covering, railing,
  roof, stair, stair flight, ramp, ramp flight, footing, pile, building element proxy, door,
  window, furniture, furnishing element, flow / sanitary / air terminal, light fixture,
  discrete accessory, transport element, chimney, shading device, and `IfcSpace`.
  Attribute lists follow the chosen schema (e.g. `IfcFurniture` becomes
  `IfcFurnishingElement` in IFC2X3, door/window types become styles). Other classes are
  written as `IfcBuildingElementProxy` with the class name in `ObjectType`, and a warning.
- **Properties.** `{"Pset_WallCommon":{"IsExternal":true,"FireRating":"REI60"}}`: strings →
  `IfcLabel` (`IfcText` over 255 chars), booleans → `IfcBoolean`, integers → `IfcInteger`,
  other numbers → `IfcReal`, `{"type":"IfcLengthMeasure","value":2.5}` for explicit types;
  `null` is skipped. Quantities: `{"Qto_WallBaseQuantities":{"Length":4000,
  "NetVolume":{"type":"volume","value":2.4}}}` (type from the name when omitted:
  `*Area*`, `*Volume*`, `*Count*`, `*Weight*`, else length).

### Building operations

`wall`, `slab`, `space`, `column`, `beam` and `box` describe a building the way
an architect would and expand into ordinary `element` requests
(`crates/ifcnext-write/src/shapes.rs`): profile extrusions, `Qto_*BaseQuantities`
(lengths in `units`, areas m², volumes m³, net of openings) and the common
property set (`Pset_WallCommon.IsExternal`, `LoadBearing`). Every other
`element` field (`name`, `material`, `type`, `color`, `psets`, `quantities`,
`key`, ...) passes through; user values win over computed ones.

- **Storeys.** Heights (`base`, `elevation`, `sill`, the z of `beam` / `box`) are
  relative to the storey; the plan coordinates are world x/y. Without `storey`
  an operation goes to the last storey added.
- **Wall openings.** `openings: [{offset, width, height, sill?, kind?, name?, fill?}]`;
  `offset` runs along the wall from `start` to the near edge of the opening.
  Each one writes an `IfcOpeningElement` (`IfcRelVoidsElement`) through the wall
  and fills it (`IfcRelFillsElement`) with an `IfcDoor` when `sill` is 0 (the
  default) or an `IfcWindow` otherwise. `kind` (`door`, `window`, `opening`)
  overrides that; `fill: false` or `kind: "opening"` leaves a bare hole and
  `fill: {...}` adds element fields (name, type, psets) to the door or window.

### Writing a file in one call

The static `create` operation runs a whole list of operations and writes the
file atomically: it goes to a temporary file that is renamed into place only
when every operation succeeded, so a failed `create` never leaves a partial
file. An existing file is an error unless `overwrite` is true. Errors name the
operation that failed, e.g. `ops[2] (wall): wall needs "height"`.

```
ifcnext_call(NULL, {"op":"create","path":"flat.ifc","units":"mm","ops":[
  {"op":"storey","name":"Level 1"},
  {"op":"wall","start":[0,0],"end":[6000,0],"thickness":200,"height":3000,"external":true,
   "openings":[{"offset":1000,"width":900,"height":2100},
               {"offset":3500,"width":1200,"height":1200,"sill":900}]},
  {"op":"slab","rect":[0,0,6000,4000],"thickness":200}]})
→ {"path":"flat.ifc","summary":{"elements":4,"openings":2,...},"results":[{"id":28},...]}
```

The same list is the input of `ifcnext create spec.json -o out.ifc` (the spec
is `{"units":..,"ops":[..]}`), of the MCP tool `ifc_create` and of
`POST /v1/create` (`ifcnext serve --allow-write`).
