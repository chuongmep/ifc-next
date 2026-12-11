# Changelog

All notable changes to ifcnext are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html) with the 0.x rules in
[docs/ABI.md](docs/ABI.md#compatibility): while the version is 0.x, breaking changes happen only
when the minor version goes up, and each one is listed here.

## [Unreleased]

The first public release. Nothing has been published to the package registries yet.

### Added

- **Core library** (`ifcnext` crate): a memory-mapped, schema-agnostic reader for IFC2X3, IFC4
  and IFC4X3 STEP files with a parallel index, a saved `.ifcx` index for instant re-opens, and
  files larger than RAM.
- **Queries**: element records with filters, selected fields, grouping and sums; the spatial
  tree, property sets and quantities.
- **Geometry**: an own kernel for extrusions, sweeps, breps, tessellations, booleans, openings and
  mapped items, run in parallel, with export to GLB, OBJ and STL.
- **Writing** (`ifcnext-write`): a streaming IFC4 / IFC2X3 writer, and building operations (walls
  with doors and windows, slabs, spaces, columns, beams, property sets) in one JSON language.
- **Editing** (`ifcnext-edit`): change attributes, properties and quantities, delete and add
  elements in existing files of any size, saving only the changes on top of the original.
- **C ABI** of 8 stable functions carrying every feature as a JSON operation, and SDKs on top of
  it for Rust, C, C++, Python, Node.js / Bun / TypeScript, .NET, Java, Kotlin, Go, Swift, Ruby
  and PHP.
- **Browser**: a WebAssembly module and a complete web viewer (streamed geometry in a worker,
  tiles, budgets and an OPFS cache).
- **Command line** (`ifcnext`): `info`, `validate`, `elements`, `tree`, `props`, `convert`,
  `index`, `create`, `edit` and more, with a JSON error contract.
- **Servers**: `ifcnext serve` (HTTP API under `/v1` and MCP at `/mcp` on one port, token auth,
  read-only by default) and `ifcnext mcp` (MCP over stdio), plus a `Dockerfile` and
  `compose.yaml`.
- Open models from bytes and from streams in every SDK, for example straight from S3, Azure Blob
  Storage or HTTP, without a temporary file.
- Models are indexed while their bytes arrive, in the SDK streams and in the browser.
- The browser streams gzip-compressed models while they download, recognising them by their
  bytes.
- The CLI and `ifcnext serve` read models from `https://`, `s3://` and `az://` locations.
- Project files: `SECURITY.md`, `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, this changelog, issue and
  pull request templates, and the license texts `COPYING` and `COPYING.LESSER`.

### Security

<!-- Filled in by the security fixes of this release. -->
