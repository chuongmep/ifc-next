<div align="center">

<img src="docs/assets/logo.svg" alt="ifcnext logo" width="112">

# ifcnext

**The fast, embeddable IFC engine: read, query, mesh, create and edit BIM models from any language or AI agent.**

[![CI](https://github.com/chuongmep/ifc-next/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/chuongmep/ifc-next/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-LGPL--3.0--or--later-0e7c66)](#license)
[![Rust](https://img.shields.io/badge/rust-1.97-f59e0b?logo=rust&logoColor=white)](rust-toolchain.toml)
[![IFC](https://img.shields.io/badge/IFC-2x3%20%C2%B7%204%20%C2%B7%204x3-0e7c66)](docs/DESIGN.md)
<br>
[![SDKs](https://img.shields.io/badge/SDKs-12%20languages-0e7c66)](#sdks)
[![MCP](https://img.shields.io/badge/MCP-server-0a5f4e)](#ai-agents-mcp)
[![Platforms](https://img.shields.io/badge/platforms-Windows%20%C2%B7%20Linux%20%C2%B7%20macOS-555)](packaging/)

[Install](#install) · [Quick start](#quick-start) · [SDKs](#sdks) · [Benchmark](#benchmark) · [Docs](#documentation)

<img src="docs/assets/overview.svg" alt="ifcnext: an IFC file goes in; the Rust engine parses, queries, meshes and writes IFC; it is used through the MCP server, SDKs in 12 languages, an HTTP API and the CLI" width="860">

</div>

ifcnext is a from-scratch Rust implementation of the core of
[IfcOpenShell](https://github.com/IfcOpenShell/IfcOpenShell). It is one small native library with no
OpenCASCADE and no generated code. You can use it as a CLI, an MCP server, an HTTP API or SDKs in 12
languages.

- ⚡ **Fast:** opens a 34 MB model in 25 ms and meshes it in 0.19 s, 50–130× faster than IfcOpenShell.
- 🪶 **Out-of-core:** files are memory-mapped (about 12 bytes per entity); meshing 80,000 products takes 0.9 s and 330 MB.
- ✏️ **Reads and writes:** query properties, quantities and spatial structure, export GLB/OBJ/STL, create new IFC, and edit huge files without loading them.
- 🤖 **Agent-ready:** `ifcnext mcp` gives Claude, VS Code or any MCP client tools to query, create and edit models.

## Install

```sh
pip install ifcnext            # Python
npm install ifcnext            # Node.js / Bun / TypeScript
dotnet add package Ifcnext     # .NET
cargo add ifcnext              # Rust
```

> [!NOTE]
> **Pre-release.** CI builds every package and tests a clean install of each, but nothing is on the
> public registries until the first tagged release. Until then, install from a CI artifact or
> [build from source](#build-from-source).

## Quick start

```python
import ifcnext

# Query
with ifcnext.open("house.ifc") as m:
    print(m.count(types=["IfcWall"]))
    for door in m.elements(types=["IfcDoor"], select=["guid", "name", "storey"]):
        print(door)

# Create
with ifcnext.Writer("flat.ifc", units="mm", project="Flat") as w:
    w.storey("Level 1", 0)
    w.wall([0, 0], [6000, 0], thickness=200, height=3000,
           openings=[{"offset": 1000, "width": 900, "height": 2100, "kind": "door"}])
    w.slab(rect=[0, 0, 6000, 4000], thickness=200)

# Edit any size of file: only the changes are kept in memory
ed = ifcnext.Editor("flat.ifc")
ed.set_property(51, "Pset_WallCommon", "FireRating", "REI60")
ed.save("flat-v2.ifc")
```

<img src="docs/assets/apartment-3d.jpg" alt="A one-bedroom apartment created with the ifcnext Writer" width="640">

<sub>A one-bedroom apartment (25 products, valid IFC4) created entirely through the Writer API.</sub>

### Command line

```sh
ifcnext info     house.ifc
ifcnext elements house.ifc -t IfcDoor -s id,name,storey -g storey
ifcnext convert  house.ifc house.glb
ifcnext create   spec.json -o out.ifc
ifcnext edit     house.ifc changes.json -o house-v2.ifc
```

### AI agents (MCP)

```sh
claude mcp add ifcnext -- ifcnext mcp --root ./models
```

Then ask the agent things like *"How many fire-rated doors are on level 2?"* or *"Set FireRating
REI60 on every external wall"*. `ifcnext serve --root ./models` exposes the same tools over HTTP
(`/v1/*`, with MCP at `/mcp`); for a team, run the prebuilt Docker image with `docker compose up -d` ([self-hosting](site/docs/self-hosting.html#docker)).

## SDKs

| Rust | C / C++ | Python | Node / TS | .NET | Java | Kotlin | Go | Swift | Ruby | PHP | WASM |
|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|
| ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |

Every SDK wraps the same [8-function C ABI](docs/ABI.md), so every language has the same operations.
✅ means CI runs that language's tests. See [`bindings/`](bindings/README.md).

### In the browser

[`bindings/web`](bindings/web/README.md) runs the engine as WebAssembly: open an `.ifc` in the page and
render it with three.js (or any WebGL engine), with no server and no conversion. Try
[`examples/web-viewer`](examples/web-viewer/), a full viewer in one HTML file.

## Benchmark

<img src="docs/assets/benchmark.svg" alt="Benchmark chart: ifcnext vs IfcOpenShell vs IFClite on a 34 MB Revit MEP model, log scale" width="720">

| 34 MB Revit MEP model | IfcOpenShell 0.9 | IFClite | **ifcnext** |
|---|--:|--:|--:|
| Open | 1.27 s | 1.71 s | **0.025 s** |
| All properties | 5.01 s | 3.02 s | **0.21 s** |
| Filtered query | 2.00 s | 2.27 s | **0.076 s** |
| Geometry (all threads) | 25.2 s | 3.26 s | **0.19 s** |
| Write 20,000 walls | 10.5 s | 1.02 s | **0.52 s** |

All three libraries answer the same question, and a time counts only when the answers match.
Times are the median of 3 fresh processes on Windows 11 (20 threads). See the full report in
[bench/COMPARISON.md](bench/COMPARISON.md), or reproduce it with `bench/compare/`.

## How it compares

|  | ifcnext | IfcOpenShell | IFClite |
|---|:-:|:-:|:-:|
| Parse, query, properties | ✅ | ✅ | ✅ |
| Geometry (extrusions, breps, booleans, sweeps) | ✅ own kernel | ✅ OCC / CGAL | ✅ |
| Files larger than RAM | ✅ | — | desktop build |
| Create IFC | ✅ building elements | ✅ full schema | ✅ building elements |
| Edit existing IFC | ✅ out-of-core | ✅ | ✅ properties |
| Languages | 12 + CLI + HTTP | Python, C++ | JS/TS, Rust |
| MCP server | ✅ | — | ✅ |
| 2D drawings, IDS, BCF, EXPRESS rules | — | ✅ | ✅ (not EXPRESS) |

ifcnext aims to be the fast, embeddable core, not a replacement for the whole IfcOpenShell
ecosystem. [docs/DESIGN.md](docs/DESIGN.md) lists what it covers and what it does not.

## Documentation

- **Guide:** open [`site/index.html`](site/index.html), or run `node site/tools/serve.mjs`.
- **Reference:** [CLI](docs/CLI.md) · [C ABI](docs/ABI.md) · [Design & geometry coverage](docs/DESIGN.md) · [Scaling benchmarks](bench/RESULTS.md)

## Build from source

```sh
cargo build --release                    # CLI + native library
cargo test --workspace
powershell -File bindings/test_all.ps1   # every SDK whose toolchain is installed
```

To release, run `python packaging/version.py set X.Y.Z` and push the tag `vX.Y.Z`. CI then
publishes to PyPI, npm, NuGet, Maven Central, RubyGems and crates.io
([releasing guide](site/docs/releasing.html)).

## Contributing

Issues and pull requests are welcome. Real-world IFC files that fail to parse or mesh are the most
valuable reports; see the [contributing guide](site/docs/contributing.html).

## License

[LGPL-3.0-or-later](https://www.gnu.org/licenses/lgpl-3.0.html), the same license as IfcOpenShell.
You can use ifcnext in both open- and closed-source software.
