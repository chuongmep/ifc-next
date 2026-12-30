//! `ifcnext query`: raw entities by `#id` or by type name / glob.

use super::{found, Ctx};
use crate::cli::{Format, Shown};
use crate::error::CommandResult;
use crate::output::{Out, RecordSink};
use crate::table::{self, Table};
use ifcnext::{query, Entity, Model};
use ifcnext_ops::ops::model as model_ops;
use std::path::Path;

pub fn run(cx: &Ctx, file: &Path, sel: &[String], json: bool) -> CommandResult {
    let (m, _) = cx.load(file)?;
    let fmt = if json && cx.fmt == Format::Text { Format::Ndjson } else { cx.fmt };
    if let Some(w) = model_ops::incomplete_warning(&m) {
        eprintln!("warning: {w}");
    }
    for t in sel {
        if let Ok(id) = t.strip_prefix('#').unwrap_or(t).parse::<u64>() {
            if m.get(id).is_none() {
                eprintln!("warning: no entity #{id}");
            }
        } else if selected(&m, t).is_empty() {
            let like = model_ops::similar(&t.to_ascii_uppercase(), m.type_counts().into_iter().map(|c| c.0));
            eprintln!("warning: the model has no {t}{}", if like.is_empty() { ". `ifcnext info FILE` shows what it has".into() } else { format!(". Did you mean {like}?") });
        }
    }
    let mut out = Out::new(fmt);
    if cx.shown == Some(Shown::Table) && !json {
        return entity_table(out, &m, sel);
    }
    let mut sink = RecordSink::new(&mut out, vec!["id".into(), "type".into(), "step".into()])?;
    for s in sel {
        for e in selected(&m, s) {
            // an entity whose arguments do not parse is an error, not "args":[]
            if fmt != Format::Text {
                e.args()?;
            }
            if fmt == Format::Text {
                sink.push_text(&e.to_step())?;
            } else {
                sink.push(&model_ops::entity_json(&e), || vec![e.id().to_string(), e.type_name().to_string(), e.to_step()])?;
            }
        }
    }
    Ok(found(sink.finish()?))
}

/// The entities `selector` names: a `#id`, or a type name or glob.
fn selected<'m>(m: &'m Model, selector: &str) -> Vec<Entity<'m>> {
    if let Ok(id) = selector.strip_prefix('#').unwrap_or(selector).parse() {
        return m.get(id).into_iter().collect();
    }
    let pattern = selector.to_ascii_uppercase();
    let types: Vec<&str> = m.type_counts().into_iter().map(|t| t.0).filter(|t| query::wildcard(t, &pattern)).collect();
    types.into_iter().flat_map(|t| m.by_type(t)).collect()
}

/// The first of the entities as a table, and how many there are.
fn entity_table(mut out: Out, m: &Model, selectors: &[String]) -> CommandResult {
    let all: Vec<Entity> = selectors.iter().flat_map(|s| selected(m, s)).collect();
    let row = |e: &Entity| {
        let step = e.to_step();
        let arguments = step.find('(').map_or("", |at| step[at..].trim_end_matches(';'));
        vec![e.id().to_string(), e.type_name().to_string(), arguments.to_string()]
    };
    let columns = ["id", "type", "arguments"].map(str::to_string).to_vec();
    let table = Table { columns, rows: all.iter().take(table::ROWS).map(row).collect(), total: all.len(), more: "All: -f text" };
    table.print(&mut out.w)?;
    Ok(found(all.len()))
}
