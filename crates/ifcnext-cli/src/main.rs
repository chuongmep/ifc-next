//! `ifcnext` command line, designed for people, scripts and AI agents:
//! - every command can emit machine-readable output (`--format json|ndjson|csv`);
//! - errors are JSON on stderr in machine formats, with stable codes and
//!   exit codes (0 ok, 1 nothing found / problems, 2 bad input, 3 internal);
//! - `describe` prints a JSON description of all commands, fields and the
//!   filter syntax, generated from the same definitions as the parser;
//! - large files stream: results are produced in bounded batches.
//!
//! Layout: [`cli`] (the clap definitions), [`cmd`] (one module per command),
//! [`output`] (`--format` output), [`error`] (failures and exit codes);
//! [`http`], [`mcp`] and [`workspace`] serve a folder, [`write`] reads glTF/OBJ.

use clap::Parser;
use cli::{Cli, Cmd, Format};
use cmd::Ctx;
use error::Fail;
use serde_json::json;
use std::process::ExitCode;

mod cli;
mod cmd;
mod error;
mod http;
mod mcp;
mod output;
mod workspace;
mod write;

fn main() -> ExitCode {
    let cli = Cli::parse();
    if let Some(n) = cli.threads {
        let _ = rayon::ThreadPoolBuilder::new().num_threads(n.max(1)).build_global();
    }
    let cx = Ctx { fmt: cli.format, no_index: cli.no_index };
    let threads = cli.threads;
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match cli.cmd {
        Cmd::Info { file, top } => cmd::info::run(&cx, &file, top),
        Cmd::Validate { file, max } => cmd::validate::run(&cx, &file, max),
        Cmd::Index { file, output } => cmd::index::run(&cx, &file, output),
        Cmd::Query { file, selectors, json } => cmd::query::run(&cx, &file, &selectors, json),
        Cmd::Elements(a) => cmd::elements::run(&cx, a),
        Cmd::Tree { file } => cmd::tree::run(&cx, &file),
        Cmd::Props { file, ids, output } => cmd::props::run(&cx, &file, &ids, output.as_deref()),
        Cmd::Convert(a) => cmd::convert::run(&cx, a),
        Cmd::Write(a) => write::run(cx.fmt, a),
        Cmd::Serve(a) => cmd::serve::serve(threads, a, cx.no_index),
        Cmd::Create { spec, output, overwrite } => cmd::create_edit::create(&cx, &spec, output, overwrite),
        Cmd::Edit { file, spec, output, overwrite } => cmd::create_edit::edit(&cx, &file, &spec, output, overwrite),
        Cmd::Mcp { root, max_models, read_only } => cmd::serve::mcp(&root, max_models, read_only, cx.no_index),
        Cmd::Describe => cmd::describe::run(),
    }));
    let r = r.unwrap_or_else(|p| {
        let msg = p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_default();
        Err(Fail::internal(msg))
    });
    match r {
        Ok(c) => c,
        Err(f) if f.is_broken_pipe() => ExitCode::SUCCESS,
        Err(f) => {
            if cx.fmt == Format::Text {
                eprintln!("error: {}", f.message);
            } else {
                eprintln!("{}", json!({"error": {"code": f.code.as_str(), "message": f.message}}));
            }
            ExitCode::from(f.exit)
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn cli_definition_is_consistent() {
        use clap::CommandFactory;
        super::Cli::command().debug_assert();
    }
}
