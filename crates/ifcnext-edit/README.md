# ifcnext-edit

[![crates.io](https://img.shields.io/crates/v/ifcnext-edit.svg)](https://crates.io/crates/ifcnext-edit) [![docs.rs](https://img.shields.io/docsrs/ifcnext-edit)](https://docs.rs/ifcnext-edit) [![license](https://img.shields.io/crates/l/ifcnext-edit.svg)](https://github.com/chuongmep/ifc-next/blob/main/COPYING.LESSER) [![MSRV](https://img.shields.io/crates/msrv/ifcnext-edit.svg)](https://crates.io/crates/ifcnext-edit)

Also included in [`ifcnext`](https://crates.io/crates/ifcnext) as `ifcnext::edit`: one dependency for every part of ifcnext.

Edit existing IFC (STEP) files of any size without loading them. The original stays
memory-mapped and edits go to an overlay; saving copies every untouched statement byte for
byte, so files larger than RAM can be edited.

- Attributes (Name, Description, Tag, PredefinedType, ...), property sets and quantity sets:
  change a value, add it to a set, or create the set. A set shared with other objects is copied
  first, so only the given object changes.
- Delete elements with their openings, fillings, parts, added features and ports; relationships
  left empty, and property sets and material usages nobody uses, go with them. What a deleted
  storey or building holds moves up to its parent.
- Add new elements (walls, slabs, columns, ...) with the
  [`ifcnext-write`](https://crates.io/crates/ifcnext-write) operations; they join the file's
  storeys, materials and types.

## Quick start

```toml
[dependencies]
ifcnext-edit = "0.10"
serde_json = "1"
```

```rust
use ifcnext_edit::Editor;
use serde_json::json;
use std::path::Path;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut e = Editor::open("model.ifc")?;
    e.set_attribute(294, &json!("Name"), &json!("Ground floor"))?;
    e.set_properties(51, "Pset_WallCommon", &[("FireRating".to_string(), json!("REI60"))])?;
    e.delete(&[245])?;
    e.save(Some(Path::new("edited.ifc")))?;
    Ok(())
}
```

The same edits as JSON operations, as the CLI (`ifcnext edit`), the HTTP API and every SDK run
them, are in [`examples/renovate.json`](examples/renovate.json).

Part of [ifcnext](https://github.com/chuongmep/ifc-next). Licensed under LGPL-3.0-or-later
(`COPYING.LESSER`, with the GPL it builds on in `COPYING`).
