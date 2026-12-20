//! `ifcnext.toml`: the environments one `ifcnext serve --config` runs.
//!
//! ```toml
//! [defaults]                      # every environment, unless it says otherwise
//! uploads = true
//!
//! [env.dev]
//! token = { env = "IFCNEXT_DEV_TOKEN" }  # every environment needs a token, or no_auth = true
//! bind  = "127.0.0.1:8081"
//! store = "./models-dev"          # a folder (relative to this file), s3://, gs://, az://
//!
//! [env.prod]
//! bind  = "0.0.0.0:8080"
//! store = "s3://acme-bim/ifc"
//! token = { env = "IFCNEXT_PROD_TOKEN" }
//! cors  = ["https://app.acme.com"]
//! [env.prod.credentials]          # this environment's storage account
//! AWS_ACCESS_KEY_ID     = { env = "PROD_AWS_ACCESS_KEY_ID" }
//! AWS_SECRET_ACCESS_KEY = { env = "PROD_AWS_SECRET_ACCESS_KEY" }
//! AWS_REGION            = "eu-west-1"
//! ```
//!
//! Each environment is a server of its own: its port, its store, its token,
//! its storage credentials. One machine runs them all; `--env prod` runs one,
//! so the same file serves a machine per environment. A secret is a value, or
//! `{ env = "NAME" }` (read from the environment) or `{ file = "path" }`
//! (Docker and Kubernetes secrets): the file itself can be committed.

use crate::error::Fail;
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    defaults: Settings,
    #[serde(default)]
    env: BTreeMap<String, Settings>,
}

/// The settings of an environment (`[env.NAME]`) or of every one (`[defaults]`).
#[derive(Deserialize, Default, Clone)]
#[serde(deny_unknown_fields)]
struct Settings {
    bind: Option<String>,
    store: Option<String>,
    token: Option<Secret>,
    admin_user: Option<String>,
    admin_password: Option<Secret>,
    no_auth: Option<bool>,
    cors: Option<Vec<String>>,
    uploads: Option<bool>,
    writes: Option<bool>,
    mcp: Option<bool>,
    max_upload_mb: Option<u64>,
    max_model_mb: Option<u64>,
    max_models: Option<usize>,
    max_connections: Option<u64>,
    rate_limit: Option<u32>,
    rate_limit_anonymous: Option<u32>,
    memory_mb: Option<u64>,
    cache_dir: Option<PathBuf>,
    cache_max_mb: Option<u64>,
    credentials: Option<BTreeMap<String, Secret>>,
}

/// A value, or where to read it.
#[derive(Deserialize, Clone)]
#[serde(untagged)]
enum Secret {
    Value(String),
    Env { env: String },
    File { file: PathBuf },
}

impl Secret {
    fn read(&self, base: &Path, what: &str) -> Result<String, Fail> {
        match self {
            Secret::Value(v) => Ok(v.clone()),
            Secret::Env { env } => std::env::var(env).map_err(|_| Fail::input(format!("{what}: the environment variable {env} is not set"))),
            Secret::File { file } => {
                let p = base.join(file);
                std::fs::read_to_string(&p).map(|s| s.trim().to_string()).map_err(|e| Fail::input(format!("{what}: cannot read {}: {e}", p.display())))
            }
        }
    }
}

/// One environment to serve, as `ifcnext serve` takes it (its flags, or an
/// `[env.NAME]` with the `[defaults]` under it).
pub struct Environment {
    /// `default` without a config file.
    pub name: String,
    pub root: PathBuf,
    pub bind: String,
    pub token: Option<String>,
    /// The admin's login (`POST /api/v1/auth/login`): username and password.
    pub admin_user: Option<String>,
    pub admin_password: Option<String>,
    pub no_auth: bool,
    pub cors: Vec<String>,
    pub allow_upload: bool,
    pub allow_write: bool,
    pub mcp: bool,
    pub max_upload_mb: u64,
    pub max_model_mb: u64,
    pub max_models: usize,
    pub max_connections: u64,
    /// Requests per minute per key (0: no limit).
    pub rate_limit: u32,
    /// Requests per minute per client without a key (0: no limit).
    pub rate_limit_anonymous: u32,
    /// The memory its open models may take, in MB (0: no limit); `None`: a
    /// share of what the server may use (see `serve`).
    pub memory_mb: Option<u64>,
    pub cache_dir: PathBuf,
    pub cache_max_mb: u64,
    /// The storage credentials of the environment (`None`: from the environment).
    pub credentials: Option<HashMap<String, String>>,
}

/// The defaults of the settings no flag or file gives.
pub struct Defaults {
    pub bind: String,
    pub max_upload_mb: u64,
    pub max_model_mb: u64,
    pub max_models: usize,
    pub max_connections: u64,
    pub rate_limit: u32,
    pub rate_limit_anonymous: u32,
    pub cache_dir: PathBuf,
    pub cache_max_mb: u64,
}

/// The environments of the file at `path` (all, or those `only` names, in
/// that order), and the memory the whole server may use (`[defaults] memory_mb`).
pub fn load(path: &Path, only: &[String], d: &Defaults) -> Result<(Vec<Environment>, Option<u64>), Fail> {
    let text = std::fs::read_to_string(path).map_err(|e| Fail::input(format!("{}: {e}", path.display())))?;
    let file: File = toml::from_str(&text).map_err(|e| Fail::input(format!("{}: {e}", path.display())))?;
    let base = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    if file.env.is_empty() {
        return Err(Fail::input(format!("{}: no environment: add one, e.g. [env.dev] with store = \"./models\"", path.display())));
    }
    let names: Vec<String> = if only.is_empty() { file.env.keys().cloned().collect() } else { only.to_vec() };
    if let Some(dup) = names.iter().enumerate().find(|(i, n)| names[..*i].contains(n)).map(|(_, n)| n) {
        return Err(Fail::input(format!("--env names {dup} twice")));
    }
    let environments = names
        .iter()
        .map(|name| {
            let own = file.env.get(name).ok_or_else(|| Fail::input(format!("{}: no [env.{name}] (there are: {})", path.display(), file.env.keys().cloned().collect::<Vec<_>>().join(", "))))?;
            environment(name, own, &file.defaults, base, d)
        })
        .collect::<Result<_, _>>()?;
    Ok((environments, file.defaults.memory_mb))
}

fn environment(name: &str, own: &Settings, all: &Settings, base: &Path, d: &Defaults) -> Result<Environment, Fail> {
    macro_rules! pick {
        ($f:ident) => {
            own.$f.clone().or_else(|| all.$f.clone())
        };
    }
    let what = |k: &str| format!("[env.{name}] {k}");
    let store = pick!(store).ok_or_else(|| Fail::input(format!("{}: missing (a folder, s3://bucket/prefix, gs://bucket/prefix or az://account/container)", what("store"))))?;
    let root = match crate::remote::Location::parse(&store) {
        Some(_) => PathBuf::from(store),
        None => base.join(store.strip_prefix("file://").unwrap_or(&store)),
    };
    let credentials = match pick!(credentials) {
        Some(table) => Some(table.iter().map(|(k, v)| Ok((k.clone(), v.read(base, &what(&format!("credentials.{k}")))?))).collect::<Result<HashMap<_, _>, Fail>>()?),
        None => None,
    };
    Ok(Environment {
        name: name.to_string(),
        root,
        bind: pick!(bind).unwrap_or_else(|| d.bind.clone()),
        token: pick!(token).map(|t| t.read(base, &what("token"))).transpose()?,
        admin_user: pick!(admin_user),
        admin_password: pick!(admin_password).map(|t| t.read(base, &what("admin_password"))).transpose()?,
        no_auth: pick!(no_auth).unwrap_or(false),
        cors: pick!(cors).unwrap_or_default(),
        allow_upload: pick!(uploads).unwrap_or(false),
        allow_write: pick!(writes).unwrap_or(false),
        mcp: pick!(mcp).unwrap_or(true),
        max_upload_mb: pick!(max_upload_mb).unwrap_or(d.max_upload_mb),
        max_model_mb: pick!(max_model_mb).unwrap_or(d.max_model_mb),
        max_models: pick!(max_models).unwrap_or(d.max_models),
        max_connections: pick!(max_connections).unwrap_or(d.max_connections),
        rate_limit: pick!(rate_limit).unwrap_or(d.rate_limit),
        rate_limit_anonymous: pick!(rate_limit_anonymous).unwrap_or(d.rate_limit_anonymous),
        // only an environment's own: [defaults] memory_mb is the whole server's
        memory_mb: own.memory_mb,
        cache_dir: pick!(cache_dir).map(|c| base.join(c)).unwrap_or_else(|| d.cache_dir.clone()),
        cache_max_mb: pick!(cache_max_mb).unwrap_or(d.cache_max_mb),
        credentials,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defaults() -> Defaults {
        Defaults { bind: "127.0.0.1:8080".into(), max_upload_mb: 1024, max_model_mb: 4096, max_models: 16, max_connections: 512, rate_limit: 1000, rate_limit_anonymous: 100, cache_dir: "/tmp/c".into(), cache_max_mb: 10240 }
    }

    fn load_str(text: &str, only: &[&str]) -> Result<Vec<Environment>, String> {
        let dir = std::env::temp_dir().join(format!("ifcnext_cfg_{}_{}", std::process::id(), text.len()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("ifcnext.toml");
        std::fs::write(&p, text).unwrap();
        let only: Vec<String> = only.iter().map(|s| s.to_string()).collect();
        let r = load(&p, &only, &defaults()).map(|(s, _)| s).map_err(|e| e.message);
        let _ = std::fs::remove_dir_all(&dir);
        r
    }

    #[test]
    fn environments_take_the_defaults() {
        std::env::set_var("IFCNEXT_TEST_CFG_TOKEN", "0123456789abcdef0123");
        let text = r#"
            [defaults]
            uploads = true
            cors = ["https://app.example.com"]
            [env.dev]
            store = "models"
            [env.prod]
            bind = "0.0.0.0:9000"
            store = "s3://bkt/ifc"
            uploads = false
            token = { env = "IFCNEXT_TEST_CFG_TOKEN" }
            [env.prod.credentials]
            AWS_REGION = "eu-west-1"
        "#;
        let environments = load_str(text, &[]).unwrap();
        let (dev, prod) = (&environments[0], &environments[1]);
        assert_eq!((dev.name.as_str(), prod.name.as_str()), ("dev", "prod"));
        assert!(dev.allow_upload && !prod.allow_upload);
        assert_eq!(dev.bind, "127.0.0.1:8080");
        // relative to the file
        assert!(dev.root.ends_with("models") && dev.root.starts_with(std::env::temp_dir()), "{}", dev.root.display());
        assert_eq!(prod.root, PathBuf::from("s3://bkt/ifc"));
        assert_eq!(prod.token.as_deref(), Some("0123456789abcdef0123"));
        assert_eq!(prod.cors, ["https://app.example.com"]);
        assert_eq!(prod.credentials.as_ref().unwrap()["AWS_REGION"], "eu-west-1");
        assert!(dev.credentials.is_none());
        assert_eq!(load_str(text, &["prod"]).unwrap().len(), 1);
    }

    #[test]
    fn mistakes_are_named() {
        let e = |t: &str, only: &[&str]| load_str(t, only).err().unwrap();
        assert!(e("[env.dev]\nstore = \"m\"\nuplods = true\n", &[]).contains("uplods"));
        assert!(e("[env.dev]\nbind = \"x\"\n", &[]).contains("[env.dev] store: missing"));
        assert!(e("[env.dev]\nstore = \"m\"\n", &["prod"]).contains("no [env.prod] (there are: dev)"));
        assert!(e("[defaults]\nuploads = true\n", &[]).contains("no environment"));
        assert!(e("[env.dev]\nstore = \"m\"\ntoken = { env = \"IFCNEXT_SURELY_UNSET_VAR\" }\n", &[]).contains("IFCNEXT_SURELY_UNSET_VAR is not set"));
    }
}
