# ifcnext language bindings

Every binding is a thin wrapper over the same frozen 9-function C ABI
(`crates/ifcnext-ffi/include/ifcnext.h`, spec in [`docs/ABI.md`](../docs/ABI.md)).
Each one has the same shape:

- **Generic core**: load the library, check `ifcnext_abi_version() == 1`, then
  `call(op, args)` / `stream(op, args)` on any handle with a JSON request, copy and
  `ifcnext_free` every returned buffer, and raise the `{"error":{"code","message"}}`
  object as a language exception or error value carrying `code`.
  New operations work without changing a binding.
- **A few typed helpers** on `Model`: `open`, `info`, `count`, `get`, `elements`
  (stream), `entities` (stream), `close`, plus the stateless `version` call.

The library is `ifcnext.dll` / `libifcnext.so` / `libifcnext.dylib`, built by
`cargo build -p ifcnext-ffi` (add `--release` for real use). Every binding looks
for it in `IFCNEXT_LIB` first, then on the platform loader path.

## Test results

Run with `powershell -ExecutionPolicy Bypass -File bindings\test_all.ps1`
(`-Only python,node` to pick languages, `-NoBuild` to skip cargo). The script builds
`ifcnext-ffi` in debug and runs each smoke test on
`crates/ifcnext/tests/data/wall_opening.ifc`. Each test checks the ABI version, `version`,
`info` (schema IFC4, 69 entities), `count` (1 IfcWall), `get` (#100 is `Wall 'A'`),
the `elements` stream (ids 100 and 300), and two errors (a bad filter gives
`bad_request`; a missing file gives `ifc`/`io`).

These are the results observed on 2026-12-08 on Windows 11 x64 (Rust 1.97.1 MSVC,
MSVC 14.51 from VS 18, Python 3.12, Node 24.14, Bun 1.2.20, .NET SDK 8/10):

| Language | Result |
|---|---|
| rust | PASS |
| c | PASS |
| cpp | PASS |
| python | PASS |
| node | PASS |
| node (bun) | PASS |
| wasm | SKIPPED (wasm32-wasip1 target not installed; also needs an ABI allocator export (see wasm/README.md)) |
| dotnet | PASS |
| java | SKIPPED (no JDK 22+ (java/javac)) |
| kotlin | SKIPPED (no kotlinc) |
| go | SKIPPED (no go) |
| swift | SKIPPED (no swift toolchain) |
| ruby | SKIPPED (no ruby) |
| php | SKIPPED (no php) |

**The SKIPPED bindings have never been compiled or run.** They are written against
the same spec and reviewed by hand. Treat them as drafts until `test_all.ps1` passes
on a machine that has the toolchain. The script finds the toolchain on `PATH` and runs
the test with no further setup.

## Known ABI issues found while writing the bindings

1. **Header fixed.** The original `ifcnext.h` declared `typedef struct ifcnext_stream
   ifcnext_stream;` next to the function `ifcnext_stream()`, and MSVC rejected that with
   C2365. The header now declares `struct ifcnext_stream` plus the alias
   `ifcnext_stream_t`, and the binary ABI is unchanged. C, C++, Go and Swift use the
   real header. PHP repeats the declarations because PHP FFI has no preprocessor.
2. **`ifcnext_free` takes a struct by value.** Python, .NET, Node (koffi), Java FFM,
   Go, Swift and PHP handle this. Ruby's Fiddle cannot, so the Ruby binding relies on
   the platform C ABI: on Win64 it passes a pointer to a copy, and on SysV x86-64 and
   AArch64 it passes `(ptr, len)` in two registers. A pointer form such as
   `ifcnext_free_ptr(ifcnext_bytes *)` would remove this hack. The same hack covers WASM.
3. **WASM needs an exported allocator and an open-from-bytes op.** See
   [`wasm/README.md`](wasm/README.md).

## Per-language notes

### Rust — [`rust/`](rust/)
Rust uses the engine directly; no binding is involved. Add
`ifcnext = { path = "<repo>/crates/ifcnext" }` and use `ifcnext::Model::open`,
`Model::{schema, len, get, by_type, type_counts}`, and `ifcnext::query::{Query, Filter}`.
`Query::count` and `Query::run` return the same records as the `elements` operation.
`smoke.rs` is a complete example. `test_all.ps1` compiles it with `rustc` against
`target/debug/libifcnext.rlib`.

### C — [`c/`](c/)
The header is the binding. `smoke.c` shows the whole lifecycle: request strings,
`take()` to copy and free a buffer, streams, and error JSON. Build:
`cl /I <include> smoke.c ifcnext.dll.lib` (MSVC; link the import library
`ifcnext.dll.lib`, not `ifcnext.lib`, which is the static library) or
`cc -I <include> smoke.c -L<dir> -lifcnext`. Parse the JSON with a library of your
choice, such as cJSON or yyjson.

### C++ — [`cpp/ifcnext.hpp`](cpp/ifcnext.hpp)
A header-only C++17 RAII wrapper. `Handle` and `Model` close themselves, `Stream`
works with range-for, and `ifcnext::Error` carries `code()`. JSON is returned as
`std::string` so you can pair it with nlohmann/simdjson/boost.json. Build like C plus
`/EHsc /std:c++17`.

### Python — [`python/ifcnext.py`](python/ifcnext.py)
Uses ctypes from the standard library; there is no compile step and no dependency.
Copy `ifcnext.py` next to your code or onto `PYTHONPATH`, and set `IFCNEXT_LIB`
or put the library beside it.
```python
import ifcnext
with ifcnext.open("model.ifc") as m:
    print(m.info()["schema"], m.count(types=["IfcWall"]))
    for rec in m.elements(types=["IfcWall"], select=["id", "name"]):
        print(rec)
```
Errors raise `ifcnext.Error` with `.code`. Streams close when exhausted, on error,
or when garbage-collected.

### Node.js / Bun / TypeScript — [`node/`](node/)
Uses [koffi](https://koffi.dev) (prebuilt N-API FFI; nothing to compile, about 3 MB).
Run `npm install` in `bindings/node`. The same file runs under Bun (tested), and
`ifcnext.d.ts` provides the TypeScript types.
```js
const ifcnext = require("./ifcnext");
const m = ifcnext.open("model.ifc");
for (const rec of m.elements({ types: ["IfcWall"] })) console.log(rec);
m.close();
```
Streams are iterators. Breaking out of a `for…of` calls `return()`, which frees the
native stream. Errors throw `IfcError` with `.code`.

### WebAssembly — [`wasm/`](wasm/) (untested)
`ifcnext-wasm.mjs` is the JS glue for a `wasm32-wasip1` build, using `node:wasi` or a
browser WASI shim. It is blocked on the ABI items above; see its README.

### .NET (C#, F#, VB) — [`dotnet/Ifcnext.cs`](dotnet/Ifcnext.cs)
A single source file using P/Invoke and `System.Text.Json`, with no NuGet
dependencies. It targets net8.0+ and needs `AllowUnsafeBlocks`.
`NativeLibrary.SetDllImportResolver` honours `IFCNEXT_LIB`. Run the smoke test with
`dotnet run --project bindings/dotnet/Smoke -- model.ifc`.
```csharp
using var m = Ifcnext.Model.Open("model.ifc");
foreach (var rec in m.Elements(types: new[] { "IfcWall" })) Console.WriteLine(rec);
```

### Java — [`java/`](java/) (not run here)
Uses the Foreign Function & Memory API (`java.lang.foreign`, final in **JDK 22**)
and has no dependencies. Run with `--enable-native-access=ALL-UNNAMED`. JSON is
returned as `String` for Jackson/Gson. Build:
`javac -d out src/dev/ifcnext/Ifcnext.java src/Smoke.java`.
**JDK 8–21 fallback:** use JNA (`net.java.dev.jna:jna`). Map
`ifcnext_bytes` as a `Structure` with `ByValue`/`ByReference` variants and the handles
as `Pointer`. The nine calls then map one-to-one onto the FFM code in `Ifcnext.java`.

### Kotlin — [`kotlin/src/Ifcnext.kt`](kotlin/src/Ifcnext.kt) (not run here)
Idiomatic sugar on top of the Java binding: `use {}`, `Sequence<String>` records, and
named/default arguments. It needs JDK 22+ at runtime. Build:
`kotlinc -cp <java out> src/*.kt -include-runtime -d smoke.jar`.

### Go — [`go/`](go/) (not run here)
Uses cgo and includes the repository's `ifcnext.h` through `#cgo CFLAGS`. Build with
`CGO_LDFLAGS="-L<libdir> -lifcnext"`. On Windows cgo needs MinGW gcc, which links
`ifcnext.dll` directly. Call `Records.Next()/JSON()/Decode()/Err()`; errors are `*ifcnext.Error`.
Test: `IFCNEXT_FIXTURE=<file> go test -v`.

### Swift — [`swift/`](swift/) (not run here)
A SwiftPM package. The `CIfcnext` system-library module wraps the repository's `ifcnext.h` and
links `ifcnext`. Use `swift run -Xlinker -L<libdir> Smoke model.ifc`. On Windows,
link against an import library named `ifcnext.lib`. Cargo's `ifcnext.lib` is the
*static* library, so either copy `ifcnext.dll.lib` to a separate directory as
`ifcnext.lib`, or link statically with the system libraries Rust needs.

### Ruby — [`ruby/ifcnext.rb`](ruby/ifcnext.rb) (not run here)
Uses Fiddle from the standard library, so there is no gem and no compile step.
It needs Ruby 3.1+ for endless method definitions. `Ifcnext.open(path) { |m| ... }`
closes the model, records are `Enumerable`, and errors raise `Ifcnext::Error#code`.
See issue 2 for `ifcnext_free`.

### PHP — [`php/Ifcnext.php`](php/Ifcnext.php) (not run here)
Uses the FFI extension and needs PHP 8.1+. Enable it with `ffi.enable=1` (CLI) or
preloading. Records can be iterated with `foreach`, and errors throw
`Ifcnext\IfcException` with `->errorCode` (`$code` is taken by `\Exception`). Run:
`php -d ffi.enable=1 smoke_test.php model.ifc`.
