//! `ifcnext props`: property sets of objects as JSON (or CSV rows).

use super::{found, Ctx};
use crate::cli::Format;
use crate::error::R;
use crate::output::csv_cell;
use ifcnext::meta::{self, json_str};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

pub fn run(cx: &Ctx, file: &Path, ids: &[u64], output: Option<&Path>) -> R {
    let (m, _) = cx.load(file)?;
    let idx = meta::pset_index(&m);
    let ids: Vec<u64> = if ids.is_empty() {
        let mut v: Vec<u64> = idx.keys().copied().collect();
        v.sort_unstable();
        v
    } else {
        ids.to_vec()
    };
    let mut w: Box<dyn Write> = match output {
        Some(p) => Box::new(BufWriter::new(File::create(p)?)),
        None => Box::new(BufWriter::new(std::io::stdout())),
    };
    // text and json: one JSON array; ndjson: one object per line; csv: rows
    // with the properties as a JSON cell
    let array = matches!(cx.fmt, Format::Text | Format::Json);
    match cx.fmt {
        Format::Csv => writeln!(w, "id,type,guid,name,properties")?,
        Format::Ndjson => {}
        _ => write!(w, "[")?,
    }
    let mut n = 0usize;
    for id in &ids {
        let Some(e) = m.get(*id) else {
            eprintln!("warning: no entity #{id}");
            continue;
        };
        let a = e.args()?;
        let s = |k: usize| a.get(k).and_then(|v| v.as_str()).map(|s| s.into_owned()).unwrap_or_default();
        let props = meta::properties_json(&m, &idx, *id);
        if cx.fmt == Format::Csv {
            let cells = [id.to_string(), e.type_name().to_string(), s(0), s(2), props];
            writeln!(w, "{}", cells.iter().map(|c| csv_cell(c)).collect::<Vec<_>>().join(","))?;
        } else {
            let sep = if !array { "" } else if n > 0 { ",\n" } else { "\n" };
            write!(w, r#"{sep}{{"id":{},"type":{},"guid":{},"name":{},"properties":{}}}"#, id, json_str(e.type_name()), json_str(&s(0)), json_str(&s(2)), props)?;
            if !array {
                writeln!(w)?;
            }
        }
        n += 1;
    }
    if array {
        writeln!(w, "{}]", if n > 0 { "\n" } else { "" })?;
    }
    w.flush()?;
    Ok(found(n))
}
