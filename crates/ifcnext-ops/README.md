# ifcnext-ops

[![crates.io](https://img.shields.io/crates/v/ifcnext-ops.svg)](https://crates.io/crates/ifcnext-ops) [![docs.rs](https://img.shields.io/docsrs/ifcnext-ops)](https://docs.rs/ifcnext-ops) [![license](https://img.shields.io/crates/l/ifcnext-ops.svg)](https://github.com/chuongmep/ifc-next/blob/main/COPYING.LESSER)

The ifcnext operation set: every feature of ifcnext as a named JSON operation on a model, a
writer or an editor, or as a stateless call. The C ABI that every language SDK uses, the
WebAssembly module, the HTTP API and the MCP server (`ifcnext serve`, `ifcnext mcp`) all run
these same operations, so a feature added here is available everywhere at once.

Most Rust programs want the typed crates instead:

| Crate | For |
|---|---|
| [`ifcnext`](https://crates.io/crates/ifcnext) | reading, queries, geometry |
| [`ifcnext-write`](https://crates.io/crates/ifcnext-write) | writing new IFC files |
| [`ifcnext-edit`](https://crates.io/crates/ifcnext-edit) | editing existing files |
| [`ifcnext-clash`](https://crates.io/crates/ifcnext-clash) | clash detection |
| [`ifcnext-convert`](https://crates.io/crates/ifcnext-convert) | tables, schedules and 3D files |
| [`ifcnext-validate`](https://crates.io/crates/ifcnext-validate) | data checks: rules and IDS |
| [`ifcnext-cli`](https://crates.io/crates/ifcnext-cli) | the `ifcnext` command line, HTTP API and MCP server |

Use this crate to embed the JSON protocol itself, for example in another server or binding.
The operations and their arguments are described in
[docs/ABI.md](https://github.com/chuongmep/ifc-next/blob/main/docs/ABI.md).

Part of [ifcnext](https://github.com/chuongmep/ifc-next). Licensed under LGPL-3.0-or-later
(`COPYING.LESSER`, with the GPL it builds on in `COPYING`).
