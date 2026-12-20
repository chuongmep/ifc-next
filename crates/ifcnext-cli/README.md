# ifcnext-cli

[![crates.io](https://img.shields.io/crates/v/ifcnext-cli.svg)](https://crates.io/crates/ifcnext-cli) [![license](https://img.shields.io/crates/l/ifcnext-cli.svg)](https://github.com/chuongmep/ifc-next/blob/main/COPYING.LESSER) [![MSRV](https://img.shields.io/crates/msrv/ifcnext-cli.svg)](https://crates.io/crates/ifcnext-cli)

The `ifcnext` command line for IFC (BIM) models: for people, scripts and AI agents. One binary
with a fast reader, queries, geometry export, writing and editing, clash detection, an HTTP API
and an MCP server.

```sh
cargo install ifcnext-cli     # installs the `ifcnext` binary
```

Prebuilt binaries for Windows, Linux and macOS are attached to every
[GitHub release](https://github.com/chuongmep/ifc-next/releases).

## Examples

```sh
ifcnext info model.ifc
ifcnext elements model.ifc -t IfcWall -w "storey=Level 1" -f csv
ifcnext props model.ifc --id 51
ifcnext convert model.ifc model.glb
ifcnext edit model.ifc changes.json -o edited.ifc
ifcnext validate model.ifc --rules checks.ids
ifcnext serve --root ./models          # HTTP API under /api/v1 (try it at /api/v1/docs), MCP at /mcp
ifcnext mcp --root ./models            # MCP over stdio, for AI assistants
ifcnext describe                       # the whole interface as JSON
```

Machine formats (`-f json|ndjson|csv`) stream their records and report errors as JSON with stable
exit codes. `FILE` can also be `-`, a `.ifc.gz`, an `https://` URL, `s3://bucket/key` or
`az://account/container/blob`. The full reference is in
[docs/CLI.md](https://github.com/chuongmep/ifc-next/blob/main/docs/CLI.md).

Part of [ifcnext](https://github.com/chuongmep/ifc-next). Licensed under LGPL-3.0-or-later
(`COPYING.LESSER`, with the GPL it builds on in `COPYING`).
