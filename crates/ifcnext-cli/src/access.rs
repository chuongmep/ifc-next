//! Who may do what (`ifcnext serve`): projects, and API keys that may read
//! or write some of them.
//!
//! A **project** (`POST /api/v1/projects`) is a named group of models: its
//! models are the files whose path starts with its id (`hospital/Block
//! A/ARC.ifc` is in project `hospital`).
//!
//! An **API key** (`POST /api/v1/auth/api-keys`) is `ifk_<id>_<secret>`, sent as
//! `X-API-Key` or `Authorization: Bearer`. The store keeps only the SHA-256
//! of the secret (`.ifcnext/keys/<id>.json`, see [`crate::registry`]), so it
//! is shown once, when it is made. A key has **permissions** (`read`: list,
//! download, query, convert, clash; `write`: that and upload, create, edit,
//! delete; `admin`: everything, managing projects and keys included) over
//! its **scopes** (`full_access`, or `project:<id>`, or a folder of one:
//! `project:<id>/<folder>`). The server's own token (`--token`) is an admin.
//!
//! A request works on a [`Session`]: the workspace as its [`Caller`] sees it.
//! Every model path read or written is checked against the caller
//! ([`Caller::require_access`]), whichever route named the model (REST, MCP, a path or
//! an id). The command line and MCP over stdio are [`Caller::Local`]: nothing
//! is checked.
//!
//! Lists (keys, projects, models, versions) share one shape (see [`List`]):
//! `{"data": [...], "pagination": {"total", "limit", "offset", "returned",
//! "has_more", "next_offset"}, "filters_applied": {...}}`, with `limit`
//! (default 100, at most 1000), `offset`, `search`, `sort_by`, `order`
//! (`asc`, `desc`) and `fields` (the fields of each item to return).

use crate::files::Store;
use crate::secrets::{is_same_secret, random_hex};
use crate::workspace::{Session, Workspace};
use ifcnext_ops::{ErrorCode, OpError, OpResult};
use serde_json::{json, Map, Value as Json};
use sha2::{Digest, Sha256};
use std::sync::Arc;

pub const PROJECTS: &str = ".ifcnext/projects";
pub const KEYS: &str = ".ifcnext/keys";
const KEY_PREFIX: &str = "ifk_";

/// What a request does to a model.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Access {
    Read,
    Write,
}

/// What a key may reach.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Every model, in a project or not.
    Full,
    /// A project, or a folder of it (`under`, empty: the whole project).
    Project { project: String, under: String },
}

impl Scope {
    /// `full_access`, `project:<id>` or `project:<id>/<folder>`.
    pub fn parse(s: &str) -> OpResult<Scope> {
        let s = s.trim();
        if s == "full_access" {
            return Ok(Scope::Full);
        }
        let bad = |why: &str| OpError::new(ErrorCode::BadRequest, format!("scope {s:?}: {why} (full_access, project:<id> or project:<id>/<folder>)"));
        let place = s.strip_prefix("project:").ok_or_else(|| bad("unknown scope"))?;
        let (project, under) = place.split_once('/').unwrap_or((place, ""));
        if !crate::registry::is_record_id(project) {
            return Err(bad("a project id is lower case letters, digits, - and _"));
        }
        let under = under.replace('\\', "/").trim_matches('/').to_string();
        if under.split('/').any(|p| matches!(p, "." | "..")) || under.contains("//") {
            return Err(bad("a folder of the project, without . or .."));
        }
        Ok(Scope::Project { project: project.to_string(), under })
    }

    pub fn as_string(&self) -> String {
        match self {
            Scope::Full => "full_access".into(),
            Scope::Project { project, under } if under.is_empty() => format!("project:{project}"),
            Scope::Project { project, under } => format!("project:{project}/{under}"),
        }
    }

    fn covers(&self, path: &str) -> bool {
        match self {
            Scope::Full => true,
            Scope::Project { project, under } => {
                let prefix = if under.is_empty() { format!("{project}/") } else { format!("{project}/{}/", under.to_lowercase()) };
                path_key(path).starts_with(&prefix)
            }
        }
    }

    fn sees_project(&self, id: &str) -> bool {
        match self {
            Scope::Full => true,
            Scope::Project { project, .. } => project == id,
        }
    }
}

/// How paths are compared: without case, `\` read as `/`.
fn path_key(p: &str) -> String {
    p.replace('\\', "/").trim_start_matches('/').to_lowercase()
}

/// `read`, `write` (with read), `admin` (with both).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Permissions {
    pub read: bool,
    pub write: bool,
    pub admin: bool,
}

impl Permissions {
    fn parse(list: &[String]) -> OpResult<Permissions> {
        let mut p = Permissions::default();
        for s in list {
            match s.trim().to_ascii_lowercase().as_str() {
                "read" => p.read = true,
                "write" => p.write = true,
                "admin" => p.admin = true,
                other => return Err(OpError::new(ErrorCode::BadRequest, format!("permission {other:?}: read, write or admin"))),
            }
        }
        Ok(p)
    }

    fn allows(&self, access: Access) -> bool {
        self.admin || self.write || (access == Access::Read && self.read)
    }

    fn names(&self) -> Vec<&'static str> {
        [(self.read, "read"), (self.write, "write"), (self.admin, "admin")].into_iter().filter(|(on, _)| *on).map(|(_, n)| n).collect()
    }
}

/// An API key, as stored (without its secret).
#[derive(Clone, Debug)]
pub struct Key {
    pub id: String,
    pub name: String,
    hash: String,
    /// The last 4 characters of the secret, to tell keys apart.
    tail: String,
    pub permissions: Permissions,
    pub scopes: Vec<Scope>,
    pub created_at: String,
    /// `2027-01-01T00:00:00Z`; past it the key is refused.
    pub expires_at: Option<String>,
    /// Requests per minute (`None`: the server's).
    pub rate_limit: Option<u32>,
}

impl Key {
    fn from_json(v: &Json) -> Option<Key> {
        let s = |k: &str| v.get(k).and_then(Json::as_str).map(str::to_string);
        let strings = |k: &str| v.get(k).and_then(Json::as_array).map(|a| a.iter().filter_map(Json::as_str).map(str::to_string).collect::<Vec<_>>()).unwrap_or_default();
        Some(Key {
            id: s("key_id")?,
            name: s("name").unwrap_or_default(),
            hash: s("hash")?,
            tail: s("tail").unwrap_or_default(),
            // a stored permission or scope that does not parse is left out: never more access
            permissions: Permissions::parse(&strings("permissions")).ok()?,
            scopes: strings("scopes").iter().filter_map(|s| Scope::parse(s).ok()).collect(),
            created_at: s("created_at").unwrap_or_default(),
            expires_at: s("expires_at"),
            rate_limit: v.get("rate_limit").and_then(Json::as_u64).map(|n| n.min(u32::MAX as u64) as u32),
        })
    }

    fn preview(&self) -> String {
        format!("{KEY_PREFIX}{}_...{}", self.id, self.tail)
    }

    /// What clients see of it: never the hash.
    pub fn to_json(&self) -> Json {
        json!({
            "key_id": self.id,
            "key_preview": self.preview(),
            "name": self.name,
            "permissions": self.permissions.names(),
            "scopes": self.scopes.iter().map(Scope::as_string).collect::<Vec<_>>(),
            "created_at": self.created_at,
            "expires_at": self.expires_at,
            "rate_limit": self.rate_limit,
            "status": if self.expired() { "expired" } else { "active" },
        })
    }

    fn stored(&self) -> Json {
        let mut v = self.to_json();
        if let Some(o) = v.as_object_mut() {
            o.remove("key_preview");
            o.remove("status");
        }
        v["hash"] = json!(self.hash);
        v["tail"] = json!(self.tail);
        v
    }

    fn expired(&self) -> bool {
        self.expires_at.as_deref().is_some_and(|e| e <= crate::remote::utc_now().as_str())
    }

    fn allows(&self, path: &str, access: Access) -> bool {
        self.permissions.admin || (self.permissions.allows(access) && self.scopes.iter().any(|s| s.covers(path)))
    }
}

/// Who sends a request.
#[derive(Clone, Debug)]
pub enum Caller {
    /// The person at this computer (the command line, `ifcnext mcp` on stdio): everything.
    Local,
    /// The server's own token.
    Token,
    /// The admin, logged in (`POST /api/v1/auth/login`) until `expires` (Unix seconds).
    Login { user: String, expires: u64 },
    /// Anyone, on a server without a token.
    Anonymous,
    Key(Arc<Key>),
}

impl Caller {
    pub fn rate_limit(&self) -> Option<u32> {
        match self {
            Caller::Key(k) => k.rate_limit,
            _ => None,
        }
    }

    fn is_admin(&self) -> bool {
        match self {
            Caller::Key(k) => k.permissions.admin,
            _ => true,
        }
    }

    /// Whether the caller has `access` to the model at `path` (a client path, `project/...`).
    pub fn may_access(&self, path: &str, access: Access) -> bool {
        match self {
            Caller::Key(k) => k.allows(path, access),
            _ => true,
        }
    }

    /// `forbidden` unless the caller has `access` to the model at `path`.
    pub fn require_access(&self, path: &str, access: Access) -> OpResult<()> {
        if self.may_access(path, access) {
            return Ok(());
        }
        let what = if access == Access::Write { "write" } else { "read" };
        Err(OpError::new(ErrorCode::Forbidden, format!("this API key may not {what} {path:?}: it needs the {what} permission and a scope that covers it (project:<id> or project:<id>/<folder>)")))
    }

    /// `forbidden` unless the caller is an admin (the server's token, or a key with `admin`).
    fn require_admin(&self, doing: &str) -> OpResult<()> {
        if self.is_admin() {
            return Ok(());
        }
        Err(OpError::new(ErrorCode::Forbidden, format!("{doing} needs the admin permission")))
    }

    fn sees_project(&self, id: &str) -> bool {
        match self {
            Caller::Key(k) => k.permissions.admin || k.scopes.iter().any(|s| s.sees_project(id)),
            _ => true,
        }
    }
}

/// `GET /api/v1/auth/status`: who the caller is.
pub fn status(caller: &Caller, auth_enabled: bool) -> Json {
    match caller {
        Caller::Key(k) => {
            let mut v = json!({"auth_enabled": auth_enabled, "auth_type": "api_key"});
            if let (Some(o), Some(k)) = (v.as_object_mut(), k.to_json().as_object()) {
                o.extend(k.clone());
            }
            v
        }
        Caller::Login { user, expires } => {
            let left = expires.saturating_sub(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0));
            json!({"auth_enabled": auth_enabled, "auth_type": "admin_login", "username": user, "expires_at": crate::remote::utc_after(left), "permissions": ["read", "write", "admin"], "scopes": ["full_access"]})
        }
        Caller::Anonymous => json!({"auth_enabled": auth_enabled, "auth_type": "anonymous", "permissions": ["read", "write", "admin"], "scopes": ["full_access"]}),
        Caller::Token | Caller::Local => json!({"auth_enabled": auth_enabled, "auth_type": "token", "permissions": ["read", "write", "admin"], "scopes": ["full_access"]}),
    }
}

fn sha256_hex(s: &str) -> String {
    crate::hex::encode(&Sha256::digest(s.as_bytes()))
}

/// Whether `token` looks like an API key (`ifk_...`), not the server's token.
pub fn is_api_key(token: &str) -> bool {
    token.starts_with(KEY_PREFIX)
}

/// The key `token` is, if it is one, valid and not expired.
pub fn authenticate(ws: &Workspace, token: &str) -> OpResult<Option<Caller>> {
    let Some((id, secret)) = token.strip_prefix(KEY_PREFIX).and_then(|t| t.split_once('_')) else { return Ok(None) };
    if !crate::registry::is_record_id(id) {
        return Ok(None);
    }
    let Some(st) = ws.store() else { return Ok(None) };
    // whoever sends any key reads this error: the store's own message is for the log
    let record = ws.keys.get(st, id).map_err(|e| {
        log::error!(target: "ifcnext::http", "the API keys cannot be read: {}", e.message);
        OpError::new(ErrorCode::Io, "the server cannot read its API keys now: retry")
    })?;
    let Some(key) = record.as_ref().and_then(Key::from_json) else { return Ok(None) };
    if !is_same_secret(sha256_hex(secret).as_bytes(), key.hash.as_bytes()) || key.expired() {
        return Ok(None);
    }
    Ok(Some(Caller::Key(Arc::new(key))))
}

fn store(ws: &Workspace) -> OpResult<Store<'_>> {
    ws.store().ok_or_else(|| OpError::new(ErrorCode::Forbidden, format!("projects and keys need a folder or a bucket: {} is a web server, read-only", ws.root_display())))
}

/// `2027-01-01` or `2027-01-01T08:00:00Z` as `2027-01-01T08:00:00Z`.
pub fn timestamp(s: &str) -> OpResult<String> {
    let s = s.trim();
    let bad = || OpError::new(ErrorCode::BadRequest, format!("{s:?}: a date (2027-01-01) or a UTC time (2027-01-01T08:00:00Z)"));
    let digits = |p: &str| p.bytes().all(|b| b.is_ascii_digit());
    let (date, time) = s.split_once('T').unwrap_or((s, "00:00:00Z"));
    let d: Vec<&str> = date.split('-').collect();
    let t: Vec<&str> = time.strip_suffix('Z').ok_or_else(bad)?.split(':').collect();
    let ok = d.len() == 3 && [4, 2, 2].iter().zip(&d).all(|(n, p)| p.len() == *n && digits(p)) && t.len() == 3 && t.iter().all(|p| p.len() == 2 && digits(p));
    if !ok {
        return Err(bad());
    }
    Ok(format!("{date}T{}Z", t.join(":")))
}

/// A list of strings: a JSON array, or one comma-separated string.
fn string_list(v: Option<&Json>, what: &str) -> OpResult<Option<Vec<String>>> {
    match v {
        None | Some(Json::Null) => Ok(None),
        Some(Json::String(s)) => Ok(Some(s.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect())),
        Some(Json::Array(a)) => a.iter().map(|x| x.as_str().map(str::to_string).ok_or_else(|| OpError::new(ErrorCode::BadRequest, format!("\"{what}\": a list of strings")))).collect::<OpResult<Vec<_>>>().map(Some),
        Some(_) => Err(OpError::new(ErrorCode::BadRequest, format!("\"{what}\": a list of strings"))),
    }
}

/// `POST /api/v1/auth/api-keys`: `{"name", "permissions"?: ["read"], "scopes"?:
/// ["full_access"], "expires_in_days"? | "expires_at"?, "rate_limit"?}`. The
/// reply holds the key (`"api_key": "ifk_..."`), shown this once.
pub fn create_key(ws: &Session, req: &Json) -> OpResult<Json> {
    ws.caller().require_admin("creating API keys")?;
    let st = store(ws)?;
    let name = req.get("name").and_then(Json::as_str).unwrap_or("").trim().to_string();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(OpError::new(ErrorCode::BadRequest, "an API key needs a \"name\" (at most 100 characters) that says who uses it"));
    }
    let permissions = Permissions::parse(&string_list(req.get("permissions"), "permissions")?.unwrap_or_else(|| vec!["read".into()]))?;
    if permissions == Permissions::default() {
        return Err(OpError::new(ErrorCode::BadRequest, "\"permissions\": at least one of read, write, admin"));
    }
    let scopes = string_list(req.get("scopes"), "scopes")?.unwrap_or_else(|| vec!["full_access".into()]).iter().map(|s| Scope::parse(s)).collect::<OpResult<Vec<_>>>()?;
    if scopes.is_empty() {
        return Err(OpError::new(ErrorCode::BadRequest, "\"scopes\": at least one (full_access, project:<id>, project:<id>/<folder>)"));
    }
    for s in &scopes {
        if let Scope::Project { project, .. } = s {
            if ws.projects.get(st, project)?.is_none() {
                return Err(OpError::new(ErrorCode::NotFound, format!("no project {project:?}: create it first (POST /api/v1/projects)")));
            }
        }
    }
    let expires_at = match (req.get("expires_in_days").filter(|v| !v.is_null()), req.get("expires_at").and_then(Json::as_str)) {
        (Some(_), Some(_)) => return Err(OpError::new(ErrorCode::BadRequest, "give \"expires_in_days\" or \"expires_at\", not both")),
        (Some(d), None) => {
            let days = d.as_u64().filter(|&n| (1..=36_500).contains(&n)).ok_or_else(|| OpError::new(ErrorCode::BadRequest, "\"expires_in_days\": a whole number of days, 1 or more (leave it out: never expires)"))?;
            Some(crate::remote::utc_after(days * 86_400))
        }
        (None, Some(e)) => {
            let e = timestamp(e)?;
            if e <= crate::remote::utc_now() {
                return Err(OpError::new(ErrorCode::BadRequest, format!("\"expires_at\": {e} is past")));
            }
            Some(e)
        }
        (None, None) => None,
    };
    let rate_limit = match req.get("rate_limit") {
        None | Some(Json::Null) => None,
        Some(v) => Some(v.as_u64().filter(|&n| (1..=1_000_000).contains(&n)).ok_or_else(|| OpError::new(ErrorCode::BadRequest, "\"rate_limit\": requests per minute, 1 to 1000000"))? as u32),
    };
    let id = random_hex::<8>();
    let secret = random_hex::<32>();
    let tail = secret[secret.len() - 4..].to_string();
    let key = Key { id: id.clone(), name, hash: sha256_hex(&secret), tail, permissions, scopes, created_at: crate::remote::utc_now(), expires_at, rate_limit };
    ws.keys.put(st, &id, &key.stored())?;
    let mut out = key.to_json();
    out["api_key"] = json!(format!("{KEY_PREFIX}{id}_{secret}"));
    Ok(out)
}

/// `GET /api/v1/auth/api-keys`: the keys, without secrets (`search` in the name).
pub fn list_keys(ws: &Session, q: &Map<String, Json>) -> OpResult<Json> {
    ws.caller().require_admin("listing API keys")?;
    let all: Vec<Json> = ws.keys.all(store(ws)?)?.values().filter_map(Key::from_json).map(|k| k.to_json()).collect();
    List::new(q, "created_at", &["created_at", "name", "expires_at"])?
        .only_fields(&["key_id", "key_preview", "name", "permissions", "scopes", "created_at", "expires_at", "rate_limit", "status"])?
        .text("search")
        .run(all, |k, n| k["name"].as_str().unwrap_or("").to_lowercase().contains(n))
}

pub fn get_key(ws: &Session, id: &str) -> OpResult<Json> {
    ws.caller().require_admin("reading API keys")?;
    found_key(ws, id).map(|k| k.to_json())
}

fn found_key(ws: &Workspace, id: &str) -> OpResult<Key> {
    let none = || OpError::new(ErrorCode::NotFound, format!("no API key {id:?}"));
    if !crate::registry::is_record_id(id) {
        return Err(none());
    }
    ws.keys.get(store(ws)?, id)?.as_ref().and_then(Key::from_json).ok_or_else(none)
}

/// `DELETE /api/v1/auth/api-keys/{key_id}`: the key stops working (on other
/// servers sharing the store, within 30 s for a bucket).
pub fn revoke_key(ws: &Session, id: &str) -> OpResult<Json> {
    ws.caller().require_admin("revoking API keys")?;
    let key = found_key(ws, id)?;
    ws.keys.remove(store(ws)?, id)?;
    Ok(json!({"status": "success", "message": format!("API key {:?} revoked", key.preview()), "key_id": id}))
}

// ---- projects --------------------------------------------------------------

fn project_json(v: &Json) -> Json {
    json!({"project_id": v["project_id"], "project_name": v["project_name"], "description": v["description"], "created_at": v["created_at"], "updated_at": v["updated_at"]})
}

/// `POST /api/v1/projects`: `{"project_id", "project_name"?, "description"?}`.
pub fn create_project(ws: &Session, req: &Json) -> OpResult<Json> {
    ws.caller().require_admin("creating projects")?;
    let st = store(ws)?;
    let id = req.get("project_id").and_then(Json::as_str).unwrap_or("").trim();
    if !crate::registry::is_record_id(id) {
        return Err(OpError::new(ErrorCode::BadRequest, format!("\"project_id\" {id:?}: 1 to 64 lower case letters, digits, - and _ (it starts the paths of its models: {id}/Block A/ARC.ifc)")));
    }
    if ws.projects.get(st, id)?.is_some() {
        return Err(OpError::new(ErrorCode::Exists, format!("project {id:?} exists")));
    }
    let now = crate::remote::utc_now();
    let mut v = json!({"project_id": id, "project_name": id, "description": "", "created_at": now, "updated_at": now});
    apply_project_fields(&mut v, req)?;
    ws.projects.put(st, id, &v)?;
    let mut out = project_json(&v);
    out["model_count"] = json!(0);
    Ok(out)
}

fn apply_project_fields(v: &mut Json, req: &Json) -> OpResult<()> {
    for (k, max) in [("project_name", 200), ("description", 2000)] {
        match req.get(k) {
            None | Some(Json::Null) => {}
            Some(Json::String(s)) if s.chars().count() <= max && !(k == "project_name" && s.trim().is_empty()) => v[k] = json!(s.trim()),
            Some(Json::String(s)) if s.trim().is_empty() => return Err(OpError::new(ErrorCode::BadRequest, format!("\"{k}\" is empty: 1 to {max} characters"))),
            Some(_) => return Err(OpError::new(ErrorCode::BadRequest, format!("\"{k}\": text of at most {max} characters"))),
        }
    }
    Ok(())
}

/// The project `id`, or `not_found` (also when the caller may not see it).
pub fn project(ws: &Session, id: &str) -> OpResult<Json> {
    let none = || OpError::new(ErrorCode::NotFound, format!("no project {id:?}"));
    if !crate::registry::is_record_id(id) || !ws.caller().sees_project(id) {
        return Err(none());
    }
    ws.projects.get(store(ws)?, id)?.ok_or_else(none)
}

/// `GET /api/v1/projects/{id}`: the project, with the number of its models the caller may read.
pub fn get_project(ws: &Session, id: &str) -> OpResult<Json> {
    let v = project(ws, id)?;
    let mut out = project_json(&v);
    out["model_count"] = json!(ws.models_in(id)?);
    Ok(out)
}

/// `GET /api/v1/projects`: those the caller may see, as a [`List`]
/// (`search` in the id and name; `sort_by`: created_at, project_id, project_name).
pub fn list_projects(ws: &Session, q: &Map<String, Json>) -> OpResult<Json> {
    let st = store(ws)?;
    // one listing of the store for every project's count
    let (paths, _) = ws.readable_paths()?;
    let mut all = Vec::new();
    for (id, v) in ws.projects.all(st)? {
        if ws.caller().sees_project(&id) {
            let mut p = project_json(&v);
            p["model_count"] = json!(Session::count_in(&paths, &id));
            all.push(p);
        }
    }
    List::new(q, "created_at", &["created_at", "updated_at", "project_id", "project_name", "model_count"])?
        .only_fields(&["project_id", "project_name", "description", "created_at", "updated_at", "model_count"])?
        .text("search")
        .run(all, |p, s| p["project_id"].as_str().unwrap_or("").contains(s) || p["project_name"].as_str().unwrap_or("").to_lowercase().contains(s))
}

/// `PATCH /api/v1/projects/{id}`: `{"project_name"?, "description"?}`.
pub fn update_project(ws: &Session, id: &str, req: &Json) -> OpResult<Json> {
    ws.caller().require_admin("changing projects")?;
    let mut v = project(ws, id)?;
    apply_project_fields(&mut v, req)?;
    v["updated_at"] = json!(crate::remote::utc_now());
    ws.projects.put(store(ws)?, id, &v)?;
    let mut out = project_json(&v);
    out["model_count"] = json!(ws.models_in(id)?);
    Ok(out)
}

/// `DELETE /api/v1/projects/{id}`: an empty project, or with `cascade` (and
/// uploads allowed: `deletes`) every model of it the API wrote first.
pub fn delete_project(ws: &Session, id: &str, cascade: bool) -> OpResult<Json> {
    ws.caller().require_admin("deleting projects")?;
    project(ws, id)?;
    let mut deleted = 0;
    if cascade {
        deleted = ws.delete_project_files(id)?;
    }
    let (paths, cut) = ws.readable_paths()?;
    let left = Session::count_in(&paths, id);
    if left == 0 && cut {
        return Err(OpError::new(ErrorCode::Conflict, format!("project {id:?} cannot be deleted: the bucket holds too many objects to see whether it still has models")));
    }
    if left > 0 {
        let how = if cascade { "files in the folder that the API did not write: remove them from the store" } else { "delete them first, or pass ?cascade=true" };
        return Err(OpError::new(ErrorCode::Conflict, format!("project {id:?} has {left} models: {how}")));
    }
    ws.projects.remove(store(ws)?, id)?;
    Ok(json!({"status": "success", "message": format!("project {id:?} deleted"), "project_id": id, "models_deleted": deleted}))
}

// ---- lists ---------------------------------------------------------------

/// The standard list (`limit`, `offset`, `sort_by`, `order`, `fields`, one
/// text filter), answered as `{"data", "pagination", "filters_applied"}`.
pub struct List {
    limit: usize,
    offset: usize,
    sort_by: String,
    desc: bool,
    fields: Option<Vec<String>>,
    text: Option<String>,
    text_key: &'static str,
    filters: Map<String, Json>,
    q: Map<String, Json>,
}

impl List {
    /// The arguments of `q`; `sort_by` defaults to `default` (newest first for
    /// a `*_at` field, else ascending), and must be one of `sortable`.
    pub fn new(q: &Map<String, Json>, default: &str, sortable: &[&str]) -> OpResult<List> {
        let num = |k: &str| -> OpResult<Option<usize>> {
            match q.get(k) {
                None | Some(Json::Null) => Ok(None),
                Some(Json::Number(n)) => n.as_u64().map(|n| Some(n as usize)).ok_or_else(|| OpError::new(ErrorCode::BadRequest, format!("\"{k}\" must be a whole number"))),
                Some(Json::String(s)) => s.trim().parse().map(Some).map_err(|_| OpError::new(ErrorCode::BadRequest, format!("\"{k}\" must be a whole number (got {s:?})"))),
                Some(_) => Err(OpError::new(ErrorCode::BadRequest, format!("\"{k}\" must be a whole number"))),
            }
        };
        let s = |k: &str| q.get(k).and_then(Json::as_str).map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
        let limit = num("limit")?.unwrap_or(100);
        if !(1..=1000).contains(&limit) {
            return Err(OpError::new(ErrorCode::BadRequest, "limit must be between 1 and 1000"));
        }
        let offset = num("offset")?.unwrap_or(0);
        let sort_by = s("sort_by").unwrap_or_else(|| default.to_string());
        if !sortable.contains(&sort_by.as_str()) {
            return Err(OpError::new(ErrorCode::BadRequest, format!("sort_by {sort_by:?}: one of {}", sortable.join(", "))));
        }
        let desc = match s("order").map(|o| o.to_ascii_lowercase()).as_deref() {
            None => sort_by.ends_with("_at"),
            Some("asc") => false,
            Some("desc") => true,
            Some(o) => return Err(OpError::new(ErrorCode::BadRequest, format!("order {o:?}: asc or desc"))),
        };
        let fields = s("fields").map(|f| f.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect());
        Ok(List { limit, offset, sort_by, desc, fields, text: None, text_key: "search", filters: Map::new(), q: q.clone() })
    }

    /// Refuse a name in `fields` that is not among those the items can have.
    pub fn only_fields(self, known: &[&str]) -> OpResult<List> {
        match self.fields.iter().flatten().find(|f| !known.contains(&f.as_str())) {
            Some(f) => Err(OpError::new(ErrorCode::BadRequest, format!("fields: there is no {f:?}, only {}", known.join(", ")))),
            None => Ok(self),
        }
    }

    /// The text filter is the argument `key` (`search`), compared without case.
    pub fn text(mut self, key: &'static str) -> List {
        self.text_key = key;
        self.text = self.q.get(key).and_then(Json::as_str).map(str::trim).filter(|v| !v.is_empty()).map(str::to_lowercase);
        if let Some(t) = &self.text {
            self.filters.insert(key.into(), json!(t));
        }
        self
    }

    /// Note a filter the caller applied, for `filters_applied`.
    pub fn applied(mut self, k: &str, v: Json) -> List {
        self.filters.insert(k.into(), v);
        self
    }

    /// Filter `items` with the text filter (`matches(item, lowercase text)`),
    /// sort, page and answer.
    pub fn run(self, mut items: Vec<Json>, matches: impl Fn(&Json, &str) -> bool) -> OpResult<Json> {
        if let Some(t) = &self.text {
            items.retain(|i| matches(i, t));
        }
        let key = self.sort_by.clone();
        items.sort_by(|a, b| {
            let (x, y) = (&a[&key], &b[&key]);
            let o = match (x.as_f64(), y.as_f64()) {
                (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
                _ => x.as_str().map(str::to_lowercase).cmp(&y.as_str().map(str::to_lowercase)),
            };
            // ties in a stable order: by path, or id
            o.then_with(|| a["path"].as_str().cmp(&b["path"].as_str()))
        });
        if self.desc {
            items.reverse();
        }
        let total = items.len();
        let mut data: Vec<Json> = items.into_iter().skip(self.offset).take(self.limit).collect();
        if let Some(fields) = &self.fields {
            for d in data.iter_mut() {
                if let Some(o) = d.as_object_mut() {
                    o.retain(|k, _| fields.iter().any(|f| f == k));
                }
            }
        }
        let returned = data.len();
        let has_more = self.offset + returned < total;
        let mut filters = self.filters;
        filters.insert("sort_by".into(), json!(self.sort_by));
        filters.insert("order".into(), json!(if self.desc { "desc" } else { "asc" }));
        Ok(json!({
            "data": data,
            "pagination": {"total": total, "limit": self.limit, "offset": self.offset, "returned": returned, "has_more": has_more, "next_offset": has_more.then_some(self.offset + returned)},
            "filters_applied": filters,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(perms: &[&str], scopes: &[&str]) -> Key {
        Key {
            id: "k1".into(),
            name: "ci".into(),
            hash: String::new(),
            tail: "abcd".into(),
            permissions: Permissions::parse(&perms.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap(),
            scopes: scopes.iter().map(|s| Scope::parse(s).unwrap()).collect(),
            created_at: String::new(),
            expires_at: None,
            rate_limit: None,
        }
    }

    #[test]
    fn scopes_cover_their_project_or_folder() {
        let k = key(&["read"], &["project:hospital/Block A"]);
        assert!(k.allows("hospital/Block A/ARC.ifc", Access::Read));
        assert!(k.allows("Hospital/block a/sub/STR.ifc", Access::Read), "without case");
        assert!(!k.allows("hospital/Block A/ARC.ifc", Access::Write));
        assert!(!k.allows("hospital/Block AB/ARC.ifc", Access::Read), "a folder, not a name prefix");
        assert!(!k.allows("hospital/x.ifc", Access::Read));
        let w = key(&["write"], &["project:hospital"]);
        assert!(w.allows("hospital/x.ifc", Access::Read) && w.allows("hospital/x.ifc", Access::Write));
        assert!(!w.allows("hospitality/x.ifc", Access::Read));
        let f = key(&["read"], &["full_access"]);
        assert!(f.allows("any/x.ifc", Access::Read) && !f.allows("any/x.ifc", Access::Write));
        assert!(key(&["admin"], &["project:p"]).allows("other/x.ifc", Access::Write), "admin is everything");
        assert!(Scope::parse("Hospital").is_err() && Scope::parse("project:h/../x").is_err() && Scope::parse("projects").is_err() && Scope::parse("project:").is_err());
        assert!(Permissions::parse(&["all".into()]).is_err());
        assert_eq!(Scope::parse("project:h/A/").unwrap().as_string(), "project:h/A");
    }

    #[test]
    fn callers_are_checked() {
        assert!(Caller::Local.may_access("any/x.ifc", Access::Write), "the command line");
        let c = Caller::Key(Arc::new(key(&["read"], &["project:p"])));
        assert!(c.require_access("p/a.ifc", Access::Read).is_ok());
        assert_eq!(c.require_access("p/a.ifc", Access::Write).unwrap_err().code, ErrorCode::Forbidden);
        assert_eq!(c.require_access("q/a.ifc", Access::Read).unwrap_err().code, ErrorCode::Forbidden);
        assert!(c.require_admin("x").is_err() && Caller::Token.require_admin("x").is_ok());
    }

    #[test]
    fn lists_page_sort_and_select() {
        let items: Vec<Json> = (0..5).map(|i| json!({"path": format!("p/{i}.ifc"), "bytes": 10 - i, "created_at": format!("2026-01-0{}T00:00:00Z", i + 1)})).collect();
        let q = |s: &str| serde_json::from_str::<Map<String, Json>>(s).unwrap();
        let v = List::new(&q(r#"{"limit":"2","offset":"1"}"#), "path", &["path", "bytes", "created_at"]).unwrap().run(items.clone(), |_, _| true).unwrap();
        assert_eq!(v["pagination"], json!({"total": 5, "limit": 2, "offset": 1, "returned": 2, "has_more": true, "next_offset": 3}));
        assert_eq!(v["data"][0]["path"], "p/1.ifc");
        let v = List::new(&q(r#"{"sort_by":"created_at","fields":"path"}"#), "path", &["path", "bytes", "created_at"]).unwrap().run(items.clone(), |_, _| true).unwrap();
        assert_eq!((v["data"][0].clone(), &v["filters_applied"]["order"]), (json!({"path": "p/4.ifc"}), &json!("desc")), "*_at: newest first");
        let v = List::new(&q(r#"{"sort_by":"bytes","order":"asc","offset":4}"#), "path", &["path", "bytes", "created_at"]).unwrap().run(items.clone(), |_, _| true).unwrap();
        assert_eq!((v["data"][0]["bytes"].as_u64(), &v["pagination"]["next_offset"]), (Some(10), &Json::Null));
        assert!(List::new(&q(r#"{"limit":2000}"#), "path", &["path"]).is_err());
        assert!(List::new(&q(r#"{"sort_by":"colour"}"#), "path", &["path"]).is_err());
        assert!(List::new(&q(r#"{"order":"up"}"#), "path", &["path"]).is_err());
    }

    #[test]
    fn times() {
        assert_eq!(timestamp("2027-01-02").unwrap(), "2027-01-02T00:00:00Z");
        assert_eq!(timestamp("2027-01-02T08:30:00Z").unwrap(), "2027-01-02T08:30:00Z");
        assert!(timestamp("2027-1-2").is_err() && timestamp("tomorrow").is_err() && timestamp("2027-01-02T08:30:00").is_err());
        assert!(crate::remote::utc_after(86_400) > crate::remote::utc_now());
    }

    /// Who sends a made-up key learns nothing about the store.
    #[test]
    fn a_store_error_does_not_show_the_store() {
        let vars = crate::remote::test_bucket(|_, _| (403, "<Error><Code>AccessDenied</Code><Message>no right for arn:aws:iam::1234</Message></Error>".into()));
        let ws = Workspace::with_credentials(std::path::Path::new("s3://private-bucket/p"), 1, Some(&vars)).unwrap();
        let e = authenticate(&ws, "ifk_abc_def").err().unwrap();
        assert_eq!(e.code, ErrorCode::Io);
        assert!(!e.message.contains("private-bucket") && !e.message.contains("arn:"), "{}", e.message);
    }
}
