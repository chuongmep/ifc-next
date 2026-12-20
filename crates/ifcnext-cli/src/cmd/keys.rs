//! `ifcnext keys` and `ifcnext projects`: the API keys and the projects of a
//! store (a folder or a bucket), without a server running. A server that
//! serves the store sees the change within seconds (see [`crate::registry`]).

use crate::access;
use crate::cli::{KeysCmd, ProjectsCmd};
use crate::error::{op_fail, Fail, CommandResult};
use serde_json::{json, Map, Value as Json};
use std::path::Path;
use std::process::ExitCode;

fn print(v: &Json) -> CommandResult {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
    Ok(ExitCode::SUCCESS)
}

fn open(root: &Path) -> Result<crate::workspace::Session, Fail> {
    super::serve::open_store(root).map(crate::workspace::Workspace::local)
}

pub fn keys(c: KeysCmd) -> CommandResult {
    match c {
        KeysCmd::Create { root, name, permissions, scopes, expires_in_days, rate_limit } => {
            let ws = open(&root)?;
            let v = access::create_key(&ws, &json!({"name": name, "permissions": permissions, "scopes": scopes, "expires_in_days": expires_in_days, "rate_limit": rate_limit})).map_err(op_fail)?;
            eprintln!("the key (api_key) is shown this once: keep it; clients send X-API-Key: <key>");
            print(&v)
        }
        KeysCmd::List { root } => print(&access::list_keys(&open(&root)?, &Map::from_iter([("limit".to_string(), json!(1000))])).map_err(op_fail)?),
        KeysCmd::Revoke { root, id } => print(&access::revoke_key(&open(&root)?, &id).map_err(op_fail)?),
    }
}

pub fn projects(c: ProjectsCmd) -> CommandResult {
    match c {
        ProjectsCmd::Create { root, id, name, description } => {
            let ws = open(&root)?;
            print(&access::create_project(&ws, &json!({"project_id": id, "project_name": name, "description": description})).map_err(op_fail)?)
        }
        ProjectsCmd::List { root } => print(&access::list_projects(&open(&root)?, &Map::from_iter([("limit".to_string(), json!(1000))])).map_err(op_fail)?),
        ProjectsCmd::Delete { root, id, cascade } => print(&access::delete_project(&open(&root)?, &id, cascade).map_err(op_fail)?),
    }
}
