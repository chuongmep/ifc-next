<div align="center">

# ifcnext

**Read, query, mesh, create and edit IFC (BIM) models in milliseconds, from any language or AI agent.**

[![CI](https://github.com/chuongmep/ifc-open-next/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/chuongmep/ifc-open-next/actions/workflows/ci.yml)
[![License: LGPL-3.0-or-later](https://img.shields.io/badge/license-LGPL--3.0--or--later-blue)](#license)
[![Rust 1.97](https://img.shields.io/badge/rust-1.97-orange?logo=rust)](rust-toolchain.toml)
[![IFC 2x3 · 4 · 4x3](https://img.shields.io/badge/IFC-2x3%20%C2%B7%204%20%C2%B7%204x3-0a7bbb)](docs/DESIGN.md)
[![SDKs: 12 languages](https://img.shields.io/badge/SDKs-12%20languages-5b4fd6)](#use-it-from-your-language)
[![MCP server](https://img.shields.io/badge/MCP-server-111)](#ai-agents-mcp)
[![Platforms](https://img.shields.io/badge/platforms-Windows%20%C2%B7%20Linux%20%C2%B7%20macOS%20(x64%2C%20ARM64)-555)](packaging/)

<img src="docs/assets/overview.svg" alt="ifcnext: an IFC file goes in; the Rust engine parses, queries, meshes and writes IFC; it is used through the MCP server, SDKs in 12 languages, an HTTP API and the CLI" width="900">

</div>

ifcnext is an open, from-scratch Rust implementation of the core of
[IfcOpenShell](https://github.com/IfcOpenShell/IfcOpenShell). One small native library, with no
OpenCASCADE or generated code, gives you the same IFC engine everywhere: a CLI, an MCP server for AI
agents, a self-hosted HTTP API and SDKs for 12 languages.

- **Fast.** It opens a 34 MB model in 25 ms and meshes it in 0.19 s, 50–130× faster than IfcOpenShell. [Benchmark ↓](#benchmark)
- **Small and out-of-core.** Files are memory-mapped, and the index takes about 12 bytes per entity. Meshing a 54 MB model with 80,000 products takes 0.9 s and 330 MB, where IfcOpenShell needs 140 s and 1.26 GB.
- **Reads and writes.** Query entities, properties, quantities and spatial structure, then export GLB/OBJ/STL. You can also *create* IFC (walls with doors and windows, slabs, spaces, columns, beams, furniture) and *edit* existing files (attributes, properties, quantities, deleting and adding elements) without loading them: untouched entities are copied byte for byte.
- **Built for agents.** `ifcnext mcp` gives Claude, VS Code or any MCP client tools to list, query, create and edit IFC models.

## Install

```sh
pip install ifcnext            # Python
npm install ifcnext            # Node.js / Bun / TypeScript
dotnet add package Ifcnext     # C# / F# / VB
cargo add ifcnext              # Rust
```

> **Pre-release:** the packages are built and clean-install tested by CI on every commit, but they
> are not on the public registries until the first tagged release. Until then, install the files
> from a CI run (`pip install ./ifcnext-0.1.0-py3-none-win_amd64.whl`) or
> [build from source](#build-from-source).

## 30-second tour

**Query a model (Python):**

```python
import ifcnext

with ifcnext.open("house.ifc") as m:
    print(m.count(types=["IfcWall"]))
    for door in m.elements(types=["IfcDoor"], where=["Pset_DoorCommon.FireRating?"],
                           select=["guid", "name", "storey"]):
        print(door)
```

**Create a model:**

```python
with ifcnext.Writer("flat.ifc", units="mm", project="Flat") as w:
    w.storey("Level 1", 0)
    w.wall([0, 0], [6000, 0], thickness=200, height=3000, external=True,
           openings=[{"offset": 1000, "width": 900, "height": 2100, "kind": "door"},
                     {"offset": 3000, "width": 1500, "height": 1200, "sill": 900}])
    w.slab(rect=[0, 0, 6000, 4000], thickness=200)
```

<img src="docs/assets/apartment-3d.jpg" alt="A one-bedroom apartment (walls, doors, windows, slab, furniture) created with the ifcnext Writer" width="720">

*A one-bedroom apartment created entirely through the Writer API: 25 products, valid IFC4.*

**Edit a model** (any size: the file stays memory-mapped and only the edits are kept in memory):

```python
ed = ifcnext.Editor("flat.ifc")
ed.set_property(51, "Pset_WallCommon", "FireRating", "REI60")   # id or GlobalId
ed.set_attribute(294, "Name", "Ground floor")
ed.delete(245)                       # also its openings, doors and windows
ed.column(at=[3000, 2000], width=300, height=3000, storey="Level 1")
ed.save("flat-v2.ifc")               # or ed.save() to replace flat.ifc atomically
```

**Command line:**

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

The agent receives `ifc_list_models`, `ifc_info`, `ifc_count`, `ifc_group`, `ifc_elements`, `ifc_get`,
`ifc_create` and `ifc_edit`. For example, ask it "How many fire-rated doors are on level 2?", "Build a 6×4 m
room with one door" or "Set FireRating REI60 on every external wall of level 1". `ifcnext serve --root ./models` provides the same tools over HTTP (`/v1/*`, MCP at
`/mcp`). For a team, use `docker compose up -d`.

## Use it from your language

| Rust | C / C++ | Python | Node / TS | .NET | Java | Kotlin | Go | Swift | Ruby | PHP | WASM |
|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|
| ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | 🚧 |

Every SDK wraps the same 9-function C ABI ([docs/ABI.md](docs/ABI.md)), so every language gets the
same operations: open, info, count, group, elements, entities, and the Writer. ✅ means CI runs a
smoke test in that language. See [`bindings/`](bindings/README.md).

## Benchmark

These are measured against **IfcOpenShell 0.9** (Python) and **IFClite** (`@ifc-lite`, Node). Each
library answers the same question on the same file, and a time counts only when the answers match.
The numbers are medians of 3 fresh processes on Windows 11 with a 20-thread Intel CPU.

<img src="docs/assets/benchmark.svg" alt="Benchmark chart: ifcnext vs IfcOpenShell vs IFClite on RME_basic_sample_project.ifc, log scale" width="760">

| 34 MB Revit MEP model | IfcOpenShell | IFClite | **ifcnext** |
|---|--:|--:|--:|
| Open | 1.27 s | 1.71 s | **0.025 s** |
| All properties | 5.01 s | 3.02 s | **0.21 s** |
| Filtered query (class + storey + property) | 2.00 s | 2.27 s | **0.076 s** |
| Geometry, all threads | 25.2 s | 3.26 s | **0.19 s** |
| Write 20,000 walls | 10.5 s | 1.02 s | **0.52 s** |

ifcnext times are from its Python SDK; from Node they are similar (both are in the full report).
On the small MyHouse model, IFClite meshes as fast as ifcnext (0.96 s vs 1.02 s).

The full report has three models, peak memory, the IFClite results, how each task is implemented,
the feature matrix and the known gaps: [**bench/COMPARISON.md**](bench/COMPARISON.md). You can
reproduce it with `bench/compare/`.

## How it compares

|  | ifcnext | IfcOpenShell | IFClite |
|---|:-:|:-:|:-:|
| Parse, query, properties | ✅ | ✅ | ✅ |
| Geometry (extrusions, breps, booleans, sweeps) | ✅ own kernel | ✅ OpenCASCADE / CGAL | ✅ |
| Files larger than RAM | ✅ memory-mapped | — | desktop build |
| Create IFC | ✅ building elements | ✅ full schema | ✅ building elements |
| Edit an existing IFC | ✅ attributes, properties, quantities, deletes, new elements (out-of-core) | ✅ | ✅ properties |
| Use it from | 12 languages + CLI + HTTP | Python, C++ | JS/TS, Rust |
| MCP server for AI agents | ✅ | — | ✅ |
| 2D drawings, IDS, BCF, EXPRESS rules | — | ✅ | ✅ (not EXPRESS) |

ifcnext does not aim to replace the whole IfcOpenShell ecosystem. It aims to be the fast, embeddable
core. [docs/DESIGN.md](docs/DESIGN.md) lists what is covered and what is not.

## Documentation

- **Guide** (static site, no build step): open [`site/index.html`](site/index.html), or run
  `node site/tools/serve.mjs`. It covers the quickstart, querying, large models, geometry, creating
  IFC, AI agents, self-hosting and every SDK.
- [CLI reference](docs/CLI.md) · [C ABI](docs/ABI.md) · [Design & geometry coverage](docs/DESIGN.md) · [Scaling benchmarks](bench/RESULTS.md)

## Build from source

```sh
cargo build --release          # target/release/ifcnext(.exe) + the ifcnext_ffi library
cargo test --workspace
powershell -File bindings/test_all.ps1   # every SDK whose toolchain is installed
```

Releases: `python packaging/version.py set X.Y.Z`, then tag `vX.Y.Z`. CI publishes to PyPI, npm,
NuGet, Maven Central, RubyGems and crates.io ([releasing guide](site/docs/releasing.html)).

## Contributing

Issues and pull requests are welcome. Real-world IFC files that fail to parse or mesh are the most
valuable reports. See [site/docs/contributing.html](site/docs/contributing.html).

## License

[LGPL-3.0-or-later](https://www.gnu.org/licenses/lgpl-3.0.html), the same license as IfcOpenShell. You can use it in
open and closed-source software.
