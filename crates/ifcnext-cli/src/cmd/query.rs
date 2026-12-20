//! `ifcnext query`: raw entities by `#id` or by type name / glob.

use super::{found, Ctx};
use crate::cli::Format;
use crate::error::CommandResult;
use crate::output::{Out, RecordSink};
use ifcnext::query;
use ifcnext_ops::ops::model as model_ops;
use std::path::Path;

pub fn run(cx: &Ctx, file: &Path, sel: &[String], json: bool) -> CommandResult {
    let (m, _) = cx.load(file)?;
    let fmt = if json && cx.fmt == Format::Text { Format::Ndjson } else { cx.fmt };
    let mut out = Out::new(fmt);
    let mut sink = RecordSink::new(&mut out, vec!["id".into(), "type".into(), "step".into()])?;
    let types: Vec<&str> = m.type_counts().into_iter().map(|x| x.0).collect();
    for s in sel {
        let id = s.strip_prefix('#').unwrap_or(s).parse::<u64>().ok();
        let ents: Vec<ifcnext::Entity> = match id {
            Some(id) => m.get(id).into_iter().collect(),
            None => {
                let p = s.to_ascii_uppercase();
                types.iter().filter(|t| query::wildcard(t, &p)).flat_map(|t| m.by_type(t)).collect()
            }
        };
        for e in ents {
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
