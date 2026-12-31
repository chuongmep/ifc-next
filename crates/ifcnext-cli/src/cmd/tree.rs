//! `ifcnext tree`: the spatial decomposition tree.

use super::{found, Ctx};
use crate::cli::Format;
use crate::error::CommandResult;
use crate::output::{Out, RecordSink};
use ifcnext::meta;
use ifcnext_ops::ops::model as model_ops;
use std::io::Write;
use std::path::Path;

pub fn run(cx: &Ctx, file: &Path) -> CommandResult {
    let (m, _) = cx.load(file)?;
    let mut out = Out::new(cx.fmt);
    let roots = if out.fmt == Format::Csv {
        // the columns of the table `tree` of `convert`
        let roots = meta::spatial_tree(&m);
        let mut sink = RecordSink::new(&mut out, ["id", "parent_id", "depth", "type", "name", "guid"].map(str::to_string).to_vec())?;
        let mut open: Vec<_> = roots.iter().rev().map(|r| (r, None, 0usize)).collect();
        while let Some((n, parent, depth)) = open.pop() {
            sink.push("", || vec![n.id.to_string(), parent.map_or_else(String::new, |p: u64| p.to_string()), depth.to_string(), n.ty.to_string(), n.name.clone(), n.guid.clone()])?;
            open.extend(n.children.iter().rev().map(|c| (c, Some(n.id), depth + 1)));
        }
        sink.finish()?;
        roots.len()
    } else if out.machine() {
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
    for w in model_ops::incomplete_warning(&m).into_iter().chain(model_ops::unplaced_warning(&m)) {
        eprintln!("warning: {w}");
    }
    Ok(found(roots))
}
