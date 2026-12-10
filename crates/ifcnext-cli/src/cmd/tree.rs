//! `ifcnext tree`: the spatial decomposition tree.

use super::{found, Ctx};
use crate::error::R;
use crate::output::Out;
use ifcnext::meta;
use serde_json::Value as Json;
use std::io::Write;
use std::path::Path;

pub fn run(cx: &Ctx, file: &Path) -> R {
    let (m, _) = cx.load(file)?;
    let roots = meta::spatial_tree(&m);
    let mut out = Out::new(cx.fmt);
    if out.machine() {
        let v: Json = serde_json::from_str(&format!("[{}]", roots.iter().map(|r| r.to_json()).collect::<Vec<_>>().join(","))).unwrap_or(Json::Null);
        out.doc(&v)?;
    } else {
        let mut s = String::new();
        roots.iter().for_each(|r| r.render(&mut s, 0));
        out.w.write_all(s.as_bytes())?;
    }
    out.w.flush()?;
    Ok(found(roots.len()))
}
