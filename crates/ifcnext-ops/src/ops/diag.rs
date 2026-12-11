//! Operations about the library itself, run without a handle: `log` (where
//! log records go) and `diagnostics` (the report to attach to a bug report).
//! See [`crate::log`] for what is logged.

use crate::log::{self as logger, Entry};
use crate::{ErrorCode, OpError, OpResult};
use serde_json::{json, Value as Json};
use std::path::PathBuf;

/// Records `diagnostics` reports when `recent` is not given.
pub const RECENT_DEFAULT: usize = 200;

/// Environment variables whose names (never their values) the report lists.
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
const ENV_PREFIXES: &[&str] = &["IFCNEXT_", "AWS_", "AZURE_"];

fn bad(msg: impl Into<String>) -> OpError {
    OpError::new(ErrorCode::BadRequest, msg)
}

fn records(v: Vec<Entry>) -> Json {
    Json::Array(v.iter().map(Entry::to_json).collect())
}

/// `{"level","file","stderr"}` of the current configuration.
fn config_json() -> Json {
    let c = logger::config();
    json!({"level": logger::filter_name(c.level), "file": c.file.map(|p| p.display().to_string()), "stderr": c.stderr})
}

/// `log`: `{"level"?: "off"|"error"|"warn"|"info"|"debug"|"trace", "file"?: path
/// or null (stop writing to a file), "stderr"?: bool, "since"?: seq}` →
/// `{"level","file","stderr","capacity","seq","records"?}`. Fields left out
/// keep their value; with none it only reports. `seq` is the number of the
/// last record; with `since`, `records` holds the ones after it (to follow
/// the log). A file is appended to; one that cannot be opened is an `io`
/// error and changes nothing.
pub fn log(req: &Json) -> OpResult<Json> {
    let mut c = logger::config();
    if let Some(v) = req.get("level") {
        let levels = "off, error, warn, info, debug or trace";
        let s = v.as_str().ok_or_else(|| bad(format!("\"level\" must be one of {levels}")))?;
        c.level = logger::parse_level(s).ok_or_else(|| bad(format!("\"level\" must be one of {levels} (got {s:?})")))?;
    }
    match req.get("file") {
        None => {}
        Some(Json::Null) => c.file = None,
        Some(Json::String(s)) if !s.trim().is_empty() => c.file = Some(PathBuf::from(s)),
        Some(_) => return Err(bad("\"file\" must be a path, or null to stop writing to a file")),
    }
    if let Some(v) = req.get("stderr") {
        c.stderr = v.as_bool().ok_or_else(|| bad("\"stderr\" must be true or false"))?;
    }
    if cfg!(target_arch = "wasm32") && (c.file.is_some() || c.stderr) {
        return Err(bad("the WebAssembly module keeps its log in memory only: no \"file\" or \"stderr\""));
    }
    let since = match req.get("since") {
        None | Some(Json::Null) => None,
        Some(v) => Some(v.as_u64().ok_or_else(|| bad("\"since\" must be a record number (\"seq\")"))?),
    };
    let file = c.file.clone();
    logger::configure(c).map_err(|e| OpError::io(format!("cannot open the log file {}: {e}", file.map(|p| p.display().to_string()).unwrap_or_default()), &e))?;
    let mut v = config_json();
    v["capacity"] = json!(logger::CAPACITY);
    v["seq"] = json!(logger::last_seq());
    if let Some(s) = since {
        v["records"] = records(logger::since(s));
    }
    Ok(v)
}

/// The names of the set environment variables that configure ifcnext or
/// its storage access; never their values.
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
fn env_names() -> Vec<String> {
    let mut v: Vec<String> = std::env::vars_os().filter_map(|(k, _)| k.into_string().ok()).filter(|k| ENV_PREFIXES.iter().any(|p| k.starts_with(p))).collect();
    v.sort();
    v.dedup();
    v
}

/// The browser module has no environment (reading it panics there).
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
fn env_names() -> Vec<String> {
    Vec::new()
}

/// `diagnostics`: `{"recent"?: n}` → the report to attach to a bug report:
/// `{"version","abi","host","target":{"os","arch","family","pointer_width"},
/// "build":"debug"|"release","threads","log":{"level","file","stderr","installed"},
/// "env":[names],"recent":[record..],"last_error":record|null}`, a record
/// being `{"seq","time","level","target","op"?,"message"}`. `recent`: the
/// last n records (default 200, at most the 500 kept). Nothing secret: the
/// environment is listed by name only, and log records hold no file
/// contents, credentials or URL query strings.
pub fn diagnostics(req: &Json) -> OpResult<Json> {
    let n = match req.get("recent") {
        None | Some(Json::Null) => RECENT_DEFAULT,
        Some(v) => v.as_u64().ok_or_else(|| bad("\"recent\" must be a number of records"))?.min(logger::CAPACITY as u64) as usize,
    };
    let mut log = config_json();
    log["installed"] = json!(logger::installed());
    Ok(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "abi": crate::ABI_VERSION,
        "host": logger::host(),
        "target": {
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "family": std::env::consts::FAMILY,
            "pointer_width": usize::BITS,
        },
        "build": if cfg!(debug_assertions) { "debug" } else { "release" },
        "threads": rayon::current_num_threads(),
        "log": log,
        "env": env_names(),
        "recent": records(logger::recent(n)),
        "last_error": logger::last_error().map(|e| e.to_json()),
    }))
}

#[cfg(test)]
mod tests {
    use crate::log::tests::serial;
    use crate::ops::call_static;
    use crate::ErrorCode;
    use serde_json::{json, Value as Json};

    fn call(req: Json) -> Result<Json, crate::OpError> {
        let op = req["op"].as_str().unwrap().to_string();
        crate::log::traced(&op, || call_static(&op, &req, &[])).map(|o| serde_json::from_slice(&o.json).unwrap())
    }

    #[test]
    fn log_op_reports_and_changes_the_configuration() {
        let _s = serial();
        let before = call(json!({"op": "log"})).unwrap();
        assert_eq!(before["capacity"], 500);
        assert!(before["seq"].is_u64() && before.get("records").is_none(), "{before}");
        let v = call(json!({"op": "log", "level": "DEBUG", "stderr": false})).unwrap();
        assert_eq!((v["level"].as_str(), v["stderr"].as_bool(), &v["file"]), (Some("debug"), Some(false), &Json::Null));
        // follow the log: the records after a seq
        let seq = v["seq"].as_u64().unwrap();
        let _ = call(json!({"op": "version"}));
        let v = call(json!({"op": "log", "since": seq})).unwrap();
        let recs = v["records"].as_array().unwrap();
        assert!(recs.iter().any(|r| r["op"] == "version" && r["level"] == "debug" && r["message"] == "version started"), "{v}");
        assert!(recs.iter().all(|r| r["seq"].as_u64() > Some(seq) && r["time"].as_str().is_some_and(|t| t.ends_with('Z'))), "{v}");
        // a file, then none
        let p = std::env::temp_dir().join(format!("ifcnext-logop-{}.log", std::process::id()));
        let v = call(json!({"op": "log", "file": p.to_string_lossy()})).unwrap();
        assert_eq!(v["file"], p.display().to_string());
        let v = call(json!({"op": "log", "file": null})).unwrap();
        assert_eq!(v["file"], Json::Null);
        assert!(p.exists());
        let _ = std::fs::remove_file(&p);
        // bad values change nothing
        for bad in [json!({"op": "log", "level": "loud"}), json!({"op": "log", "level": 3}), json!({"op": "log", "stderr": "yes"}), json!({"op": "log", "file": 5}), json!({"op": "log", "file": ""}), json!({"op": "log", "since": -1}), json!({"op": "log", "level": "off", "stderr": 1})] {
            assert_eq!(call(bad.clone()).unwrap_err().code, ErrorCode::BadRequest, "{bad}");
        }
        let missing = std::env::temp_dir().join("ifcnext-no-such-dir").join("a").join("b.log");
        assert_eq!(call(json!({"op": "log", "file": missing.to_string_lossy()})).unwrap_err().code, ErrorCode::Io);
        assert_eq!(call(json!({"op": "log"})).unwrap()["level"], "debug");
        call(json!({"op": "log", "level": before["level"], "stderr": before["stderr"], "file": before["file"]})).unwrap();
    }

    #[test]
    fn diagnostics_report() {
        let _s = serial();
        // an error to report
        let e = crate::log::traced("open", || crate::ops::new_object("open", &json!({"path": "no/such/model.ifc"})).map(|_| ()));
        assert_eq!(e.unwrap_err().code, ErrorCode::Ifc);
        let d = call(json!({"op": "diagnostics"})).unwrap();
        for k in ["version", "abi", "host", "target", "build", "threads", "log", "env", "recent", "last_error"] {
            assert!(d.get(k).is_some(), "{k} missing: {d}");
        }
        assert_eq!(d["abi"], 1);
        assert!(d["target"]["os"].is_string() && d["target"]["pointer_width"].as_u64() >= Some(32));
        assert!(matches!(d["build"].as_str(), Some("debug" | "release")));
        assert!(d["threads"].as_u64() >= Some(1));
        let recent = d["recent"].as_array().unwrap();
        assert!(recent.len() <= 200);
        assert!(recent.iter().any(|r| r["op"] == "open" && r["level"] == "error" && r["message"].as_str().unwrap().contains("no/such/model.ifc")), "{d}");
        assert_eq!(d["last_error"]["level"], "error");
        assert_eq!(call(json!({"op": "diagnostics", "recent": 1})).unwrap()["recent"].as_array().unwrap().len(), 1);
        assert_eq!(call(json!({"op": "diagnostics", "recent": "all"})).unwrap_err().code, ErrorCode::BadRequest);
        // listed among the operations
        let v = call(json!({"op": "version"})).unwrap();
        assert!(v["static_ops"].as_array().unwrap().iter().any(|o| o == "diagnostics"), "{v}");
        assert!(v["static_ops"].as_array().unwrap().iter().any(|o| o == "log"), "{v}");
    }

    /// The report names environment variables but never shows their values,
    /// and log records never carry them either.
    #[test]
    fn diagnostics_hold_no_secrets() {
        let _s = serial();
        const SECRET: &str = "wJalrXUtnFEMI-K7MDENG-bPxRfiCYEXAMPLEKEY";
        const TOKEN: &str = "tok-3f9a7c1e-do-not-print";
        std::env::set_var("AWS_SECRET_ACCESS_KEY", SECRET);
        std::env::set_var("IFCNEXT_TOKEN", TOKEN);
        std::env::set_var("AZURE_STORAGE_SAS_TOKEN", "sv=2024&sig=SASSIGNATURE");
        // operations that fail on a URL with a signature in its query string
        let _ = crate::log::traced("open", || crate::ops::new_object("open", &json!({"path": "https://acct.blob.core.windows.net/c/m.ifc?sv=1&sig=SASSIGNATURE"})).map(|_| ()));
        let _ = call(json!({"op": "log", "level": "trace"}));
        let d = call(json!({"op": "diagnostics", "recent": 500})).unwrap();
        let _ = call(json!({"op": "log", "level": "warn"}));
        let text = d.to_string();
        for s in [SECRET, TOKEN, "SASSIGNATURE"] {
            assert!(!text.contains(s), "{s} leaked: {text}");
        }
        let env: Vec<&str> = d["env"].as_array().unwrap().iter().filter_map(Json::as_str).collect();
        for k in ["AWS_SECRET_ACCESS_KEY", "IFCNEXT_TOKEN", "AZURE_STORAGE_SAS_TOKEN"] {
            assert!(env.contains(&k), "{k} not listed: {env:?}");
        }
        std::env::remove_var("AWS_SECRET_ACCESS_KEY");
        std::env::remove_var("IFCNEXT_TOKEN");
        std::env::remove_var("AZURE_STORAGE_SAS_TOKEN");
    }
}
