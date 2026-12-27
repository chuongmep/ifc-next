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
use cli::{Cli, Cmd, Format, Shown};
use cmd::Ctx;
use error::Fail;
use serde_json::json;
use std::process::ExitCode;

mod access;
mod cli;
mod cmd;
mod config;
mod error;
mod files;
mod hex;
mod http;
mod later;
mod login;
mod mcp;
mod mcp_args;
mod mcp_lists;
mod output;
mod records;
mod registry;
mod remote;
mod secrets;
mod table;
mod tips;
mod workspace;
mod write;

/// The logging the flags ask for: `--log-level` (or `IFCNEXT_LOG`) and `-v`
/// (the more verbose of the two), printed on stderr when `-v` or a level is
/// given (a level with `--log-file` goes to the file only), appended to
/// `--log-file`. Nothing is printed otherwise; the warnings are kept for
/// `ifcnext doctor` either way.
fn setup_logging(cli: &Cli) -> Result<(), Fail> {
    use log::LevelFilter;
    if let Some(p) = cli.log_file.as_deref().filter(|p| is_model(p)) {
        return Err(Fail::input(format!("--log-file {} is a model: write the log to another file", p.display())));
    }
    ifcnext_ops::log::set_host("cli");
    ifcnext_ops::log::init();
    let named = cli.log_level.as_deref().and_then(ifcnext_ops::log::parse_level);
    let by_v = match cli.verbose {
        0 => None,
        1 => Some(LevelFilter::Info),
        2 => Some(LevelFilter::Debug),
        _ => Some(LevelFilter::Trace),
    };
    let default = if cli.log_file.is_some() { LevelFilter::Info } else { LevelFilter::Warn };
    let level = match (named, by_v) {
        (Some(a), Some(b)) => a.max(b),
        (a, b) => a.or(b).unwrap_or(default),
    };
    let stderr = by_v.is_some() || (named.is_some_and(|l| l != LevelFilter::Off) && cli.log_file.is_none());
    let c = ifcnext_ops::log::Config { level, stderr, file: cli.log_file.clone() };
    ifcnext_ops::log::configure(c).map_err(|e| Fail::io(format!("--log-file {}: {e}", cli.log_file.as_deref().unwrap_or(std::path::Path::new("")).display()), &e))
}

/// Whether `p` is an IFC file or a packed one (gzip, zip), by how it begins:
/// lines of a log at its end would damage it.
fn is_model(p: &std::path::Path) -> bool {
    use std::io::Read;
    // a pipe or a device is none, and reading one could wait for ever
    if !std::fs::metadata(p).is_ok_and(|m| m.is_file()) {
        return false;
    }
    let mut head = Vec::new();
    let read = std::fs::File::open(p).and_then(|f| f.take(64).read_to_end(&mut head));
    let head = head.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&head).trim_ascii_start();
    let begins = |m: &&[u8]| head.get(..m.len()).is_some_and(|h| h.eq_ignore_ascii_case(m));
    read.is_ok() && [&b"ISO-10303-21"[..], b"PK\x03\x04", b"\x1f\x8b"].iter().any(begins)
}

fn main() -> ExitCode {
    let cli = Cli::try_parse().unwrap_or_else(|e| {
        let args: Vec<String> = std::env::args_os().map(|a| a.to_string_lossy().into_owned()).collect();
        if let Some(tip) = tips::for_no_command(&args).filter(|_| e.kind() == clap::error::ErrorKind::InvalidSubcommand) {
            eprintln!("error: {tip}");
            std::process::exit(2);
        }
        e.exit()
    });
    if let Some(n) = cli.threads {
        let _ = rayon::ThreadPoolBuilder::new().num_threads(n.max(1)).build_global();
    }
    let cx = Ctx { fmt: cli.format.map_or(Format::Text, Shown::format), shown: cli.format, no_index: cli.no_index };
    if let Err(f) = setup_logging(&cli) {
        return fail(cx.fmt, f);
    }
    let threads = cli.threads;
    match &cli.cmd {
        Cmd::Serve(_) | Cmd::Mcp(_) | Cmd::MakeTable { .. } | Cmd::Index { .. } => cmd::serve::limit_table_memory(),
        _ => ifcnext::cache::leave_tables(),
    }
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match cli.cmd {
        Cmd::Info { file, top, points } => cmd::info::run(&cx, &file, top, &points),
        Cmd::Validate(a) => cmd::validate::run(&cx, a),
        Cmd::Index { file, output } => cmd::index::run(&cx, &file, output),
        Cmd::MakeTable { file } => Ok(later::make_table(&file)),
        Cmd::Query { file, selectors, json } => cmd::query::run(&cx, &file, &selectors, json),
        Cmd::Elements(a) => cmd::elements::run(&cx, a),
        Cmd::Fields(a) => cmd::fields::run(&cx, a),
        Cmd::Tree { file } => cmd::tree::run(&cx, &file),
        Cmd::Props { file, ids, output } => cmd::props::run(&cx, &file, &ids, output.as_deref()),
        Cmd::Convert(a) => cmd::convert::run(&cx, a),
        Cmd::Clash(a) => cmd::clash::run(&cx, a),
        Cmd::Write(a) => write::run(cx.fmt, a),
        Cmd::Serve(a) => cmd::serve::serve(threads, a, cx.no_index),
        Cmd::Create { spec, output, overwrite } => cmd::create_edit::create(&cx, &spec, output, overwrite),
        Cmd::Edit { file, spec, output, overwrite } => cmd::create_edit::edit(&cx, &file, &spec, output, overwrite),
        Cmd::Merge { files, output, separate, coordinates, overwrite } => {
            cmd::create_edit::merge(&cx, &serde_json::json!({"models": files, "output": output, "join": !separate, "coordinates": coordinates, "overwrite": overwrite}))
        }
        Cmd::Mcp(a) => cmd::serve::mcp(a, cx.no_index),
        Cmd::Keys(c) => cmd::keys::keys(c),
        Cmd::Projects(c) => cmd::keys::projects(c),
        Cmd::Describe => cmd::describe::run(),
        Cmd::Upgrade { version, check, force } => cmd::upgrade::run(&cx, version.as_deref(), check, force),
        Cmd::Doctor { json, cache, .. } if cache.cache || cache.clean || cache.clean_all || cache.dry_run => cmd::doctor_cache::run(&cx, &cache, json),
        Cmd::Doctor { file, geometry, json, .. } => cmd::doctor::run(&cx, file.as_deref(), geometry, json),
    }));
    let r = r.unwrap_or_else(|p| {
        let msg = ifcnext_ops::panic_message(p.as_ref());
        ifcnext_ops::log::panicked("the command", &msg);
        Err(Fail::internal(msg))
    });
    let code = match r {
        Ok(c) => c,
        Err(f) if f.is_broken_pipe() => ExitCode::SUCCESS,
        Err(f) => fail(cx.fmt, f),
    };
    later::make_left_tables();
    code
}

/// Report a failure on stderr (text, or JSON in the machine formats).
fn fail(fmt: Format, f: Fail) -> ExitCode {
    if fmt == Format::Text {
        eprintln!("error: {}", f.message);
        if let Some(tip) = tips::for_error(&f.message) {
            eprintln!("tip: {tip}");
        }
    } else {
        eprintln!("{}", json!({"error": {"code": f.code.as_str(), "message": f.message}}));
    }
    ExitCode::from(f.exit)
}

#[cfg(test)]
mod tests {
    #[test]
    fn cli_definition_is_consistent() {
        use clap::CommandFactory;
        super::Cli::command().debug_assert();
    }
}
