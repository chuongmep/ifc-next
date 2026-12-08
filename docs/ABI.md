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
