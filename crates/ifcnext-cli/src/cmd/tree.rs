//! `ifcnext tree`: the spatial decomposition tree.

use super::{found, Ctx};
use crate::error::CommandResult;
use crate::output::Out;
use ifcnext::meta;
use ifcnext_ops::ops::model as model_ops;
use std::io::Write;
use std::path::Path;

pub fn run(cx: &Ctx, file: &Path) -> CommandResult {
    let (m, _) = cx.load(file)?;
    let mut out = Out::new(cx.fmt);
    let roots = if out.machine() {
        // the `tree` operation of the ABI / HTTP
        let tree = model_ops::tree(&m);
        out.doc(&tree)?;
        tree.as_array().map_or(0, Vec::len)
    } else {
        let roots = meta::spatial_tree(&m);
        let mut s = String::new();
        roots.iter().for_each(|r| r.render(&mut s, 0));
        out.w.write_all(s.as_bytes())?;
        roots.len()
    };
    out.w.flush()?;
    if let Some(w) = model_ops::unplaced_warning(&m) {
        eprintln!("warning: {w}");
    }
    Ok(found(roots))
}
