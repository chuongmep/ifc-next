<div align="center">

<img src="docs/assets/logo.svg" alt="ifcnext logo" width="112">

# ifcnext

**Read, query, mesh, create and edit IFC models from any language, from the browser, or from an AI agent.**

[![Documentation](https://img.shields.io/badge/Documentation-3ECF8E?style=for-the-badge&logo=readthedocs&logoColor=white)](https://ifcnext.org/)
[![YouTube](https://img.shields.io/badge/YouTube-%40ifcnext-FF0000?style=for-the-badge&logo=youtube&logoColor=white)](https://www.youtube.com/@ifcnext)

[![English](https://img.shields.io/badge/docs-English-0e7c66)](https://ifcnext.org/)
[![Tiếng Việt](https://img.shields.io/badge/docs-Ti%E1%BA%BFng%20Vi%E1%BB%87t-0e7c66)](https://ifcnext.org/vi/)
[![中文](https://img.shields.io/badge/docs-%E4%B8%AD%E6%96%87-0e7c66)](https://ifcnext.org/zh/)
[![日本語](https://img.shields.io/badge/docs-%E6%97%A5%E6%9C%AC%E8%AA%9E-0e7c66)](https://ifcnext.org/ja/)

[![CI](https://github.com/chuongmep/ifc-next/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/chuongmep/ifc-next/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-LGPL--3.0--or--later-0e7c66)](#license)
[![Rust](https://img.shields.io/badge/rust-1.88%2B-f59e0b?logo=rust&logoColor=white)](Cargo.toml)
[![IFC](https://img.shields.io/badge/IFC-2x3%20%C2%B7%204%20%C2%B7%204x3-0e7c66)](docs/DESIGN.md)
<br>
[![SDKs](https://img.shields.io/badge/SDKs-12%20languages-0e7c66)](#sdks)
[![MCP](https://img.shields.io/badge/MCP-server-0a5f4e)](#ai-agents-mcp)
[![Platforms](https://img.shields.io/badge/platforms-Windows%20%C2%B7%20Linux%20%C2%B7%20macOS-555)](packaging/)

[Install](#install) · [Quick start](#quick-start) · [SDKs](#sdks) · [Benchmark](#benchmark) · [Docs](#documentation)

<img src="docs/assets/overview.svg" alt="ifcnext: an IFC model goes into one Rust engine that parses, queries, meshes and writes it; you use it from AI agents (MCP), SDKs in 12 languages, an HTTP API, the command line and the browser (WASM)" width="860">

</div>

ifcnext is an independent Rust implementation of an IFC toolkit (not affiliated with
[IfcOpenShell](https://github.com/IfcOpenShell/IfcOpenShell) and sharing no code with it). It
began as a question: how fast can an IFC library be if it maps the file instead of loading it, and
has its own small geometry kernel instead of OpenCASCADE? It turns out to be quite fast. You get a
single native library and a CLI. Everything else (the SDKs, the HTTP server, the MCP server, the
browser build) wraps that library.

What that gets you in practice:

- A 34 MB Revit model opens in 24 ms and is fully meshed in 0.16 s. On our benchmark that is 50 to
  160 times faster than IfcOpenShell.
- Files are memory-mapped, so memory stays at about 12 bytes per entity. Meshing 80,000 products
  takes 0.6 s and 330 MB.
- It reads and writes. You can query properties, quantities and the spatial tree, convert models
  to CSV, Excel, SQLite, Parquet, DuckDB, a Primavera P6 schedule, GLB, glTF, OBJ, STL or USD,
  create new IFC files, and edit very large files without loading them.
- `ifcnext validate` checks a model against buildingSMART IDS 1.0 files or your own rules
  (formulas, or a CSV / Excel table of checks) in one parallel pass.
- `ifcnext mcp` lets Claude, VS Code or any other MCP client query models, and create and edit
  them with `--allow-write` (without it, they say what they would change).

## Install

Pick what you use. Each package already contains everything it needs: no compiler, nothing to build.

| Use ifcnext from | Install with |
|---|---|
| **Command line** on Windows | `irm https://ifcnext.org/install.ps1 \| iex` (in PowerShell) |
| **Command line** on macOS, Linux | `curl -fsSL https://ifcnext.org/install.sh \| sh` |
| **Python** | `pip install ifcnext` |
| **JavaScript / TypeScript** (Node.js, Bun) | `npm install @chuongmep/ifcnext` |
| **C# / .NET** | `dotnet add package Ifcnext` |
| **Rust** | `cargo add ifcnext` |
| **Ruby** | `gem install ifcnext` |
| **Claude, VS Code and other AI agents** | install the command line, then see [AI agents](#ai-agents-mcp) |
| Java, Kotlin, C, C++, Go, PHP, Swift | download from [Releases](https://github.com/chuongmep/ifc-next/releases): [step by step](https://ifcnext.org/docs/installation#packages) |

Check the command line with `ifcnext --version`. Other ways to get it (a plain download, Docker) are on the
[Installation](https://ifcnext.org/docs/installation) page.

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

# Edit. Only your changes are held in memory, so file size doesn't matter.
ed = ifcnext.Editor("flat.ifc")
ed.set_property(51, "Pset_WallCommon", "FireRating", "REI60")
ed.save("flat-v2.ifc")
```

<img src="docs/assets/apartment-3d.jpg" alt="A one-bedroom apartment created with the ifcnext Writer" width="640">

<sub>This one-bedroom apartment (25 products, valid IFC4) was written entirely with the Writer API.</sub>

### Command line

```sh
ifcnext info     house.ifc
ifcnext elements house.ifc -t IfcDoor -s id,name,storey -g storey
ifcnext convert  house.ifc house.glb
ifcnext convert  house.ifc house.xlsx -t IfcWall
ifcnext create   spec.json -o out.ifc
ifcnext edit     house.ifc changes.json -o house-v2.ifc
ifcnext merge    house.ifc pipes.ifc -o building.ifc
ifcnext validate house.ifc --rules requirements.ids
```

### AI agents (MCP)

```sh
claude mcp add ifcnext -- ifcnext mcp --root ./models
```

Now you can ask things like *"How many fire-rated doors are on level 2?"* or *"Set FireRating REI60
on every external wall"*.

To share this with a team, run `ifcnext serve --root ./models`. It offers the same tools over HTTP:
a REST API under `/api/v1/*` (try it at `/api/v1/docs`; `/api/v1/openapi.json` describes it) and MCP
at `/mcp`. There is also a Docker image,
`ghcr.io/chuongmep/ifc-next`, that you start with `docker compose up -d` (see [self-hosting](https://ifcnext.org/docs/self-hosting#docker)).

## SDKs

| Rust | C / C++ | Python | Node / TS | .NET | Java | Kotlin | Go | Swift | Ruby | PHP | WASM |
|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|
| ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |

All of them sit on the same [8-function C ABI](docs/ABI.md), so an operation that works in one
language works in all of them. A ✅ means CI runs that language's tests. The details are in
[`bindings/`](bindings/README.md).

### In the browser

[`bindings/web`](bindings/web/README.md) (`npm install @chuongmep/ifcnext-web`) compiles the engine to WebAssembly. The page reads the
`.ifc` itself and hands three.js (or any WebGL engine) ready-to-draw buffers, with no server and no
conversion step. To see it working, open [`examples/web-viewer`](examples/web-viewer/), a complete
viewer in one HTML file.

## Benchmark

<img src="docs/assets/benchmark.svg" alt="Benchmark chart: ifcnext vs IfcOpenShell vs IFClite on a 34 MB Revit MEP model, log scale" width="720">

| 34 MB Revit MEP model | IfcOpenShell 0.9 | IFClite | **ifcnext** |
|---|--:|--:|--:|
| Open | 1.24 s | 1.71 s | **0.024 s** |
| All properties | 4.74 s | 3.02 s | **0.21 s** |
| Filtered query | 1.90 s | 2.27 s | **0.067 s** |
| Geometry (all threads) | 25.2 s | 3.26 s | **0.16 s** |
| Write 20,000 walls | 9.50 s | 0.97 s | **0.55 s** |

Each library answers the same question, and a time only counts if the answers match. The numbers
are the median of 3 fresh processes on Windows 11 with 20 threads; for IfcOpenShell and IFClite, the
fastest of several sessions. IFClite runs as WebAssembly in Node.js, the others as native code. The
full report is in [bench/COMPARISON.md](bench/COMPARISON.md), and `bench/compare/` reproduces it. It also has
[web-ifc](https://github.com/ThatOpen/engine_web-ifc), on public models that everybody can download.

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
| IDS checks | ✅ IDS 1.0 + own rules | ✅ | ✅ |
| 2D drawings, BCF, EXPRESS rules | — | ✅ | ✅ (not EXPRESS) |

ifcnext is not trying to replace the IfcOpenShell ecosystem. It covers the part most programs need
and does it quickly. If you need drawings, BCF or EXPRESS rule checks, use IfcOpenShell.
[docs/DESIGN.md](docs/DESIGN.md) lists exactly what is covered and what is not.

## Documentation

- **Guide:** [ifcnext.org](https://ifcnext.org/) ([Installation](https://ifcnext.org/docs/installation) · [Quick start](https://ifcnext.org/docs/quickstart))
- **Other languages:** the whole guide is also in [Tiếng Việt](https://ifcnext.org/vi/), [中文](https://ifcnext.org/zh/) and [日本語](https://ifcnext.org/ja/)
- **Videos:** demos and walkthroughs on [YouTube @ifcnext](https://www.youtube.com/@ifcnext)
- **Research article:** [Out-of-core indexing and parallel geometry for large building information models](paper/ifcnext-paper.pdf), with [scripts and raw data](paper/README.md)
- **Reference:** [CLI](docs/CLI.md) · [C ABI](docs/ABI.md) · [Design & geometry coverage](docs/DESIGN.md) · [Scaling benchmarks](bench/RESULTS.md)

## Building from source

You only need this to work on ifcnext itself: [Build from source](https://ifcnext.org/docs/build-from-source)
and [Contributing](https://ifcnext.org/docs/contributing).

```sh
cargo build --release                    # CLI + native library
cargo test --workspace
```

To cut a release, run `python packaging/version.py set X.Y.Z` and push the tag `vX.Y.Z`. CI
publishes to PyPI, npm, NuGet, RubyGems and crates.io, and to Maven Central once its secrets are
set (it is not there yet). The steps are in the [releasing guide](https://ifcnext.org/docs/releasing).

## Compatibility

ifcnext is 0.x. Breaking changes happen only when the minor version goes up (0.1 to 0.2), and
each one is listed in the [CHANGELOG](CHANGELOG.md). The eight C functions and the ABI version are
stable. Within a minor version the JSON operations only gain new operations and new fields, so
clients must ignore fields they do not know. Details: [docs/ABI.md](docs/ABI.md#compatibility).

## Contributing

Issues and pull requests are welcome. The most useful thing you can send is a real IFC file that
fails to parse or mesh. See [CONTRIBUTING.md](CONTRIBUTING.md) and the
[contributing guide](https://ifcnext.org/docs/contributing). To report a vulnerability, see
[SECURITY.md](SECURITY.md).

## License

ifcnext is licensed under the [GNU Lesser General Public License v3.0 or later](COPYING.LESSER)
(LGPL-3.0-or-later; it builds on the GPL-3.0 text in [COPYING](COPYING)). In short, and not as
legal advice:

- **Closed-source apps may use it.** The SDK packages load ifcnext as a separate shared library
  (`.dll` / `.so` / `.dylib`), and that use is allowed in proprietary software.
- **Changes to ifcnext itself** that you distribute must be made available under the LGPL.
- **Static linking** (the Rust crates, the WebAssembly module, the static C library) is allowed
  too, but then you must let users relink your program with a modified ifcnext (LGPL-3.0
  section 4d), for example by offering your object files.
- **Ship the notices** with your program: `COPYING`, `COPYING.LESSER` and
  `THIRD-PARTY-LICENSES.txt`.

Every package (wheel, npm, NuGet, gem, jars, the PHP and C/C++ zips) contains these three files,
and the Docker image has them in `/usr/share/licenses/ifcnext/`. `THIRD-PARTY-LICENSES.txt`
lists the licenses of the Rust crates compiled into the binaries.
