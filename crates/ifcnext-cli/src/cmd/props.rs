//! `ifcnext props`: property sets of objects as JSON (or CSV rows).

use super::{found, Ctx};
use crate::cli::Format;
use crate::error::CommandResult;
use ifcnext::common::csv_cell;
use ifcnext::meta;
use ifcnext_ops::ops::model::{incomplete_warning, ObjectProps};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

pub fn run(cx: &Ctx, file: &Path, ids: &[u64], output: Option<&Path>) -> CommandResult {
    if let Some(p) = output {
        super::not_the_input(file, p)?;
    }
    let (m, _) = cx.load(file)?;
    if let Some(w) = incomplete_warning(&m) {
        eprintln!("warning: {w}");
    }
    let idx = meta::pset_index(&m);
    let units = ifcnext::units::Units::of(&m);
    let ids: Vec<u64> = if ids.is_empty() {
        // the objects: materials have properties too, and are asked for by id
        let mut v: Vec<u64> = idx.keys().copied().filter(|&id| !m.type_of(id).is_some_and(|t| t.starts_with("IFCMATERIAL"))).collect();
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
    let (mut n, mut own_units) = (0usize, 0usize);
    for id in &ids {
        let Some(e) = m.get(*id) else {
            eprintln!("warning: no entity #{id}");
            continue;
        };
        let mut object = ObjectProps::new(&m, &idx, &units, &e, &e.args()?);
        own_units += usize::from(object.own_units != "{}");
        if cx.fmt == Format::Csv {
            let cells = [object.id.to_string(), object.type_name, object.guid.unwrap_or_default(), object.name.unwrap_or_default(), object.properties];
            writeln!(w, "{}", cells.iter().map(|c| csv_cell(c)).collect::<Vec<_>>().join(","))?;
        } else {
            let sep = if !array { "" } else if n > 0 { ",\n" } else { "\n" };
            // this command writes "" for a missing GlobalId or name (the operation: null)
            object.guid.get_or_insert_default();
            object.name.get_or_insert_default();
            write!(w, "{sep}{}", object.to_json())?;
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
    if cx.fmt == Format::Csv && own_units > 0 {
        eprintln!("warning: {own_units} object(s) have values in a unit of their own, not the one of the project: -f json gives it as own_units");
    }
    Ok(found(n))
}
