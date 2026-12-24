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

use crate::cli::ServeArgs;
use crate::error::Fail;
use crate::http::TrustedProxies;
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// Bytes in a megabyte (`--max-upload-mb`).
pub const MB: u64 = 1 << 20;

/// Declares the settings of a server, each on one line, as two structs:
/// [`Settings`] holds their values; [`FileSettings`] is what a table of
/// `ifcnext.toml` may say, under the same names.
///
/// A new setting is a line here, a flag in [`ServeArgs`], and a line in
/// [`Settings::from_flags`]; the server reads it from `http::Config::settings`.
macro_rules! settings {
    ($($(#[$doc:meta])* $name:ident: $type:ty,)*) => {
        /// The settings of a server: what it allows, and its limits.
        #[derive(Clone)]
        pub struct Settings {
            $($(#[$doc])* pub $name: $type,)*
        }

        /// An environment (`[env.NAME]`), or every one (`[defaults]`), as the file has it.
        #[derive(Deserialize, Default)]
        #[serde(deny_unknown_fields)]
        struct FileSettings {
            bind: Option<String>,
            store: Option<String>,
            token: Option<Secret>,
            admin_user: Option<String>,
            admin_password: Option<Secret>,
            $($name: Option<$type>,)*
            credentials: Option<BTreeMap<String, Secret>>,
        }

        impl FileSettings {
            /// The value of each setting: this environment's, else that of
            /// `[defaults]`, else `otherwise`.
            fn values(&self, defaults: &FileSettings, otherwise: &Settings) -> Settings {
                Settings {
                    $($name: self.$name.as_ref().or(defaults.$name.as_ref()).unwrap_or(&otherwise.$name).clone(),)*
                }
            }
        }
    };
}

settings! {
    /// Serve other machines without credentials (behind an auth proxy).
    no_auth: bool,
    /// Origins (exact, e.g. `https://app.example.com`) that browsers may call from; `*` (any) needs a token.
    cors: Vec<String>,
    /// Accept uploads and deletes.
    uploads: bool,
    /// Allow `create`, `edit` and `convert` to a file.
    writes: bool,
    /// Serve MCP at `/mcp`.
    mcp: bool,
    /// The largest upload (0: no limit).
    max_upload_mb: u64,
    /// The largest model held in memory (0: no limit).
    max_model_mb: u64,
    /// Models kept open.
    max_models: usize,
    /// Connections served at once; more get a 503.
    max_connections: u64,
    /// Requests per minute per API key (0: no limit).
    rate_limit: u32,
    /// Requests per minute per client address without a key, and for wrong
    /// credentials (0: no limit).
    rate_limit_anonymous: u32,
    /// Proxies, besides those on this machine, whose `X-Forwarded-For` names the client.
    trusted_proxies: TrustedProxies,
    /// The memory its open models may take (0: no limit); `None`: a share of
    /// what the server may use (see `serve`).
    memory_mb: Option<u64>,
    /// Where models of a bucket are copied, and compressed ones unpacked.
    cache_dir: PathBuf,
    /// The most kept in `cache_dir` (0: no limit).
    cache_max_mb: u64,
}

impl Settings {
    /// What the flags say. `--memory-mb` is the whole server's, not one environment's.
    pub fn from_flags(a: &ServeArgs, default_cache_dir: impl FnOnce() -> PathBuf) -> Settings {
        Settings {
            no_auth: a.no_auth,
            cors: crate::http::parse_cors(a.cors.as_deref()),
            uploads: a.allow_upload,
            writes: a.allow_write,
            mcp: !a.no_mcp,
            max_upload_mb: a.max_upload_mb,
            max_model_mb: a.max_model_mb,
            max_models: a.max_models,
            max_connections: a.max_connections,
            rate_limit: a.rate_limit,
            rate_limit_anonymous: a.rate_limit_anonymous,
            trusted_proxies: a.trusted_proxies.clone(),
            memory_mb: None,
            cache_dir: a.cache_dir.clone().unwrap_or_else(default_cache_dir),
            cache_max_mb: a.cache_max_mb,
        }
    }

    /// What an environment of a file has when the file does not say: the
    /// limits of the flags, but nothing the flags allow. A flag never opens
    /// up an environment.
    fn otherwise(self) -> Settings {
        Settings { no_auth: false, cors: Vec::new(), uploads: false, writes: false, mcp: true, ..self }
    }

    /// The default limits, nothing allowed.
    #[cfg(test)]
    pub fn for_tests() -> Settings {
        Settings { no_auth: false, cors: Vec::new(), uploads: false, writes: false, mcp: true, max_upload_mb: 1024, max_model_mb: 4096, max_models: 16, max_connections: 512, rate_limit: 1000, rate_limit_anonymous: 100, trusted_proxies: TrustedProxies::default(), memory_mb: None, cache_dir: PathBuf::new(), cache_max_mb: 10240 }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    defaults: FileSettings,
    #[serde(default)]
    env: BTreeMap<String, FileSettings>,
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
    /// The storage credentials of the environment (`None`: from the environment).
    pub credentials: Option<HashMap<String, String>>,
    pub settings: Settings,
}

/// The environments of the file at `path` (all, or those `only` names, in
/// that order), and the memory the whole server may use (`[defaults] memory_mb`).
/// What the file does not say is taken from the flags: the address `bind`, and
/// the limits of `flags` (see [`Settings::otherwise`]).
pub fn load(path: &Path, only: &[String], bind: &str, flags: Settings) -> Result<(Vec<Environment>, Option<u64>), Fail> {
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
    let otherwise = flags.otherwise();
    let environments = names
        .iter()
        .map(|name| {
            let own = file.env.get(name).ok_or_else(|| Fail::input(format!("{}: no [env.{name}] (there are: {})", path.display(), file.env.keys().cloned().collect::<Vec<_>>().join(", "))))?;
            environment(name, own, &file.defaults, base, bind, &otherwise)
        })
        .collect::<Result<_, _>>()?;
    Ok((environments, file.defaults.memory_mb.flatten()))
}

fn environment(name: &str, own: &FileSettings, defaults: &FileSettings, base: &Path, bind: &str, otherwise: &Settings) -> Result<Environment, Fail> {
    macro_rules! pick {
        ($f:ident) => {
            own.$f.clone().or_else(|| defaults.$f.clone())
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
    let mut settings = own.values(defaults, otherwise);
    // only an environment's own: [defaults] memory_mb is the whole server's
    settings.memory_mb = own.memory_mb.flatten();
    if let Some(dir) = pick!(cache_dir) {
        settings.cache_dir = base.join(dir);
    }
    Ok(Environment {
        name: name.to_string(),
        root,
        bind: pick!(bind).unwrap_or_else(|| bind.to_string()),
        token: pick!(token).map(|t| t.read(base, &what("token"))).transpose()?,
        admin_user: pick!(admin_user),
        admin_password: pick!(admin_password).map(|t| t.read(base, &what("admin_password"))).transpose()?,
        credentials,
        settings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The flags allow everything: an environment of a file must not get it from them.
    fn flags() -> Settings {
        Settings { no_auth: true, cors: vec!["*".into()], uploads: true, writes: true, mcp: false, cache_dir: "/tmp/c".into(), ..Settings::for_tests() }
    }

    fn load_str(text: &str, only: &[&str]) -> Result<Vec<Environment>, String> {
        let dir = std::env::temp_dir().join(format!("ifcnext_cfg_{}_{}", std::process::id(), text.len()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("ifcnext.toml");
        std::fs::write(&p, text).unwrap();
        let only: Vec<String> = only.iter().map(|s| s.to_string()).collect();
        let r = load(&p, &only, "127.0.0.1:8080", flags()).map(|(s, _)| s).map_err(|e| e.message);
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
        assert!(dev.settings.uploads && !prod.settings.uploads);
        assert_eq!(dev.bind, "127.0.0.1:8080");
        // relative to the file
        assert!(dev.root.ends_with("models") && dev.root.starts_with(std::env::temp_dir()), "{}", dev.root.display());
        assert_eq!(prod.root, PathBuf::from("s3://bkt/ifc"));
        assert_eq!(prod.token.as_deref(), Some("0123456789abcdef0123"));
        assert_eq!(prod.settings.cors, ["https://app.example.com"]);
        assert_eq!(prod.credentials.as_ref().unwrap()["AWS_REGION"], "eu-west-1");
        assert!(dev.credentials.is_none());
        assert_eq!(load_str(text, &["prod"]).unwrap().len(), 1);
    }

    /// Flags that open up a server are not an environment's; their limits are.
    #[test]
    fn flags_give_environments_their_limits_only() {
        let text = "[defaults]\nmemory_mb = 900\nmax_models = 3\n[env.a]\nstore = \"m\"\nmax_models = 5\n[env.b]\nstore = \"m\"\nmemory_mb = 100\ncache_dir = \"c\"\nwrites = true\n";
        let environments = load_str(text, &[]).unwrap();
        let (a, b) = (&environments[0].settings, &environments[1].settings);
        assert!(!a.no_auth && a.cors.is_empty() && !a.uploads && !a.writes && a.mcp);
        assert!(!b.uploads && b.writes);
        assert_eq!((a.max_models, b.max_models, a.max_model_mb), (5, 3, 4096));
        assert_eq!((a.memory_mb, b.memory_mb), (None, Some(100)), "[defaults] memory_mb is the whole server's");
        assert_eq!(a.cache_dir, PathBuf::from("/tmp/c"), "the flag's, as it is");
        assert!(b.cache_dir.starts_with(std::env::temp_dir()) && b.cache_dir.ends_with("c"), "relative to the file");
    }

    #[test]
    fn trusted_proxies_are_addresses_or_networks() {
        let environments = load_str("[defaults]\ntrusted_proxies = [\"10.0.0.0/24\"]\n[env.a]\nstore = \"m\"\n[env.b]\nstore = \"m\"\ntrusted_proxies = []\n", &[]).unwrap();
        assert_eq!(environments[0].settings.trusted_proxies, "10.0.0.0/24".parse().unwrap());
        assert_eq!(environments[1].settings.trusted_proxies, TrustedProxies::default());
        let e = load_str("[env.a]\nstore = \"m\"\ntrusted_proxies = [\"caddy\"]\n", &[]).err().unwrap();
        assert!(e.contains("caddy") && e.contains("a network"), "{e}");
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
