# ifcnext for WebAssembly (WASI) — UNTESTED

> **For browsers, use [`bindings/web`](../web/README.md)**: it is built, tested in CI, needs no
> WASI shim and opens files from bytes. This folder is the C-ABI-over-WASI binding for
> server-side runtimes and is still a draft.

Status: written, **not run**. The `wasm32-*` Rust targets are not installed on the
machine where the bindings were verified, and the ABI is missing one function the
glue needs (below). `bindings/test_all.ps1` reports this binding as `SKIPPED`.

## Build (once the blockers below are resolved)

```powershell
rustup target add wasm32-wasip1
cargo build -p ifcnext-ffi --target wasm32-wasip1 --release
# -> target/wasm32-wasip1/release/ifcnext.wasm
```

`wasm32-wasip1` rather than `wasm32-unknown-unknown`: the engine memory-maps files
(`memmap2`) and uses threads (`rayon`, the `elements` worker thread). Under WASI the
file is read through the WASI filesystem (preopened directories) and those parts
need a single-threaded / read-into-memory fallback in `crates/ifcnext`. Whether the
crate compiles for wasm32 today has not been checked.

## Use (Node; browsers need a WASI shim)

```js
import { load } from "./ifcnext-wasm.mjs";
const ifc = await load("ifcnext.wasm", { preopens: { "/data": "./models" } });
const m = ifc.open("/data/model.ifc");
console.log(m.info().schema, m.count({ types: ["IfcWall"] }));
for (const rec of m.elements({ types: ["IfcWall"], select: ["id", "name"] })) console.log(rec);
m.close();
```

TypeScript types: `ifcnext-wasm.d.ts` (the reply types are shared with `bindings/node/ifcnext.d.ts`).

## ABI requests this binding depends on

1. **An exported allocator.** On native targets the host passes pointers to its own
   memory; a wasm host must first copy the request into the module's linear memory.
   Proposal: `uint8_t *ifcnext_alloc(size_t len)` returning memory that
   `ifcnext_free((ifcnext_bytes){ptr, len})` releases (same `Box<[u8]>` allocator).
   This adds one function to the frozen 9 (or can be exported only on wasm32).
2. **Opening from bytes.** Browsers have no filesystem: `{"op":"open"}` should accept
   the file as the binary input. `ifcnext_new` has no `in`/`in_len` parameters, so
   this needs either an `ifcnext_new` variant with input, or an op such as
   `{"op":"open.bytes"}` run through `ifcnext_call` that returns a handle id.
3. `ifcnext_free` takes `ifcnext_bytes` **by value**; the glue assumes the wasm32 C
   ABI passes this 8-byte struct indirectly (pointer to a copy), which must be checked
   against the generated `.wasm` (`wasm-objdump -x`) when the target is available.
