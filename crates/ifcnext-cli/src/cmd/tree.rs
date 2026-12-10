//! `ifcnext tree`: the spatial decomposition tree.

use super::{found, Ctx};
use crate::error::R;
use crate::output::Out;
use ifcnext::meta;
use serde_json::{json, Value as Json};
use std::io::Write;
use std::path::Path;

pub fn run(cx: &Ctx, file: &Path) -> R {
    let (m, _) = cx.load(file)?;
    let roots = meta::spatial_tree(&m);
    let mut out = Out::new(cx.fmt);
    if out.machine() {
        out.doc(&Json::Array(roots.iter().map(node_json).collect()))?;
    } else {
        let mut s = String::new();
        roots.iter().for_each(|r| r.render(&mut s, 0));
        out.w.write_all(s.as_bytes())?;
    }
    out.w.flush()?;
    Ok(found(roots.len()))
}

/// `{id, type, name, guid, children}`, as `meta::Node::to_json` writes it.
fn node_json(n: &meta::Node) -> Json {
    json!({"id": n.id, "type": n.ty, "name": n.name, "guid": n.guid, "children": n.children.iter().map(node_json).collect::<Vec<_>>()})
}
