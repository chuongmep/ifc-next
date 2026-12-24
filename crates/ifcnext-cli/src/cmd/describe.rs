//! `ifcnext describe`: every command, field, filter, format and exit code as JSON.

use crate::cli::Cli;
use crate::error::CommandResult;
use clap::CommandFactory;
use ifcnext::query;
use serde_json::{json, Value as Json};
use std::process::ExitCode;

/// Machine-readable description generated from the clap definitions.
pub fn run() -> CommandResult {
    let cmd = Cli::command();
    let arg = |a: &clap::Arg| {
        json!({
            "name": a.get_id().as_str(),
            "long": a.get_long(),
            "short": a.get_short().map(|c| c.to_string()),
            "positional": a.is_positional(),
            "required": a.is_required_set(),
            "takes_value": a.get_action().takes_values(),
            "repeatable": matches!(a.get_action(), clap::ArgAction::Append),
            "default": a.get_default_values().iter().map(|v| v.to_string_lossy().to_string()).collect::<Vec<_>>(),
            "values": a.get_possible_values().iter().map(|v| v.get_name().to_string()).collect::<Vec<_>>(),
            "help": a.get_help().map(|h| h.to_string()),
            "details": a.get_long_help().map(|h| h.to_string()),
            "env": a.get_env().map(|e| e.to_string_lossy().to_string()),
        })
    };
    let commands: Vec<Json> = cmd
        .get_subcommands()
        // (`index` is hidden from people only: programs may use it)
        .filter(|s| s.get_name() != "make-table")
        .map(|s| {
            json!({
                "name": s.get_name(),
                "aliases": s.get_all_aliases().collect::<Vec<_>>(),
                "about": s.get_about().map(|h| h.to_string()),
                "details": s.get_long_about().map(|h| h.to_string()),
                "args": s.get_arguments().filter(|a| !a.is_global_set() && a.get_id() != "help").map(arg).collect::<Vec<_>>(),
            })
        })
        .collect();
    let v = json!({
        "name": "ifcnext",
        "version": env!("CARGO_PKG_VERSION"),
        "global_args": cmd.get_arguments().filter(|a| a.get_id() != "help" && a.get_id() != "version").map(arg).collect::<Vec<_>>(),
        "commands": commands,
        "record_fields": query::FIELDS,
        "property_fields": "Any property or quantity as `PropertySetName.PropertyName` (case-insensitive fallback)",
        "filter_syntax": {
            "operators": {"=": "equals (numbers numerically, text case-insensitively, * and ? wildcards)", "!=": "not equal", "~": "contains (case-insensitive)", ">": "greater", ">=": "greater or equal", "<": "less", "<=": "less or equal", "FIELD?": "field present", "!FIELD?": "field absent"},
            "combine": "repeat --where; all must match",
            "examples": ["type=IFCWALL", "storey=Level 1", "Pset_WallCommon.IsExternal=true", "Qto_WallBaseQuantities.NetVolume>2.5", "name~door", "!Pset_DoorCommon.FireRating?"],
        },
        "formats": {"text": "human readable", "json": "one JSON document", "ndjson": "one JSON record per line (streaming)", "csv": "header + rows (records and groups)"},
        "exit_codes": {"0": "success", "1": "nothing found / validation problems", "2": "bad input (file, arguments, IFC syntax)", "3": "internal error"},
        "errors": "in json/ndjson/csv formats errors are printed to stderr as {\"error\":{\"code\":...,\"message\":...}}; codes: bad_input, io, ifc, internal",
        "large_files": "files are memory-mapped; the first command that opens a large one saves its index in the cache, and later commands open it instantly (`ifcnext doctor --cache` shows the cache)",
    });
    println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
    Ok(ExitCode::SUCCESS)
}
