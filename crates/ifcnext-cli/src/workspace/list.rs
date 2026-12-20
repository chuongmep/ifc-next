//! The list of models: the files the API wrote and the IFC files of the root.

use super::paths::{client_path, is_model, OWN_DIR};
use super::store::version_json;
use super::Workspace;
use crate::access::{self, Need};
use ifcnext_ops::OpResult;
use serde_json::{json, Value as Json};
use std::fs;
use std::path::Path;

impl Workspace {
    /// The models (see [`Workspace::list_query`]), every one up to 1000.
    #[cfg(test)]
    pub fn list(&self) -> OpResult<Json> {
        self.list_query(&json!({}), true)
    }

    /// The models the caller may read, as a list (see [`access::List`]).
    /// `req` (strings of a query string, or JSON):
    ///
    /// - `project_id`: the models of a project; `under`: those in a folder (of
    ///   the project, or of the root); `search`: whose file name holds it (without case)
    /// - `created_after`, `created_before`: a date or UTC time (files written
    ///   through the API; plain files have no such time and are left out)
    /// - `sort_by`: `path` (default), `name`, `created_at`, `bytes`; `order`: `asc`, `desc`
    /// - `limit` (1 to 1000, default 100), `offset`, `fields`
    ///
    /// `legacy` (`GET /api/v1/models`, MCP `ifc_list_models`): the models are in
    /// `"models"`, not `"data"`, and `limit` defaults to 1000.
    pub fn list_query(&self, req: &Json, legacy: bool) -> OpResult<Json> {
        let mut q = req.as_object().cloned().unwrap_or_default();
        if legacy && q.get("limit").is_none_or(Json::is_null) {
            q.insert("limit".into(), json!(1000));
        }
        let s = |k: &str| q.get(k).and_then(Json::as_str).map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
        let project = s("project_id");
        if let Some(p) = &project {
            access::project(self, p)?;
        }
        let under = s("under").map(|u| u.replace('\\', "/").trim_matches('/').to_lowercase()).filter(|u| !u.is_empty());
        let prefix = match (&project, &under) {
            (Some(p), Some(u)) => Some(format!("{p}/{u}/")),
            (Some(p), None) => Some(format!("{p}/")),
            (None, Some(u)) => Some(format!("{u}/")),
            (None, None) => None,
        };
        let after = s("created_after").map(|t| access::timestamp(&t)).transpose()?;
        let before = s("created_before").map(|t| access::timestamp(&t)).transpose()?;
        let mut list = access::List::new(&q, "path", &["path", "name", "created_at", "bytes", "version"])?.text("search");
        for (k, v) in [("project_id", &project), ("under", &under), ("created_after", &after), ("created_before", &before)] {
            if let Some(v) = v {
                list = list.applied(k, json!(v));
            }
        }
        let mut all = self.all_models()?;
        all.retain(|m| {
            let path = m["path"].as_str().unwrap_or_default();
            let created = m["created_at"].as_str();
            access::can(path, Need::Read)
                && prefix.as_ref().is_none_or(|p| path.to_lowercase().starts_with(p.as_str()))
                && after.as_ref().is_none_or(|a| created.is_some_and(|c| c >= a.as_str()))
                && before.as_ref().is_none_or(|b| created.is_some_and(|c| c < b.as_str()))
        });
        let mut out = list.run(all, |m, t| m["name"].as_str().unwrap_or("").to_lowercase().contains(t))?;
        if legacy {
            if let Some(o) = out.as_object_mut() {
                let data = o.remove("data").unwrap_or(json!([]));
                o.insert("models".into(), data);
            }
        }
        if self.root.is_web() {
            out["note"] = json!("models on a web server cannot be listed: open them by their path");
        }
        Ok(out)
    }

    /// How many models of project `id` the caller may read.
    pub fn models_in(&self, id: &str) -> OpResult<usize> {
        Ok(Self::count_in(&self.readable_paths()?, id))
    }

    /// The paths (lower case) of the models the caller may read.
    pub fn readable_paths(&self) -> OpResult<Vec<String>> {
        Ok(self.all_models()?.iter().filter_map(|m| m["path"].as_str()).filter(|p| access::can(p, Need::Read)).map(str::to_lowercase).collect())
    }

    /// How many of `paths` ([`Workspace::readable_paths`]) are in project `id`.
    pub fn count_in(paths: &[String], id: &str) -> usize {
        let prefix = format!("{id}/");
        paths.iter().filter(|p| p.starts_with(&prefix)).count()
    }

    /// Every model: the latest version of each file the API wrote (with its
    /// `id`, `version` and `created`), then the IFC files (`.ifc`, `.ifc.gz`)
    /// under the root (recursively) that no such file hides; sorted by path.
    fn all_models(&self) -> OpResult<Vec<Json>> {
        if self.root.is_web() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        let mut named = std::collections::HashSet::new();
        if let Some(st) = self.root.store() {
            for m in self.files.latest(st).map_err(|e| self.root.hide(e))? {
                named.insert(m.path.to_lowercase());
                let mut v = version_json(&m);
                v["indexed"] = json!(false);
                out.push(v);
            }
        }
        for (path, bytes, indexed) in self.plain_models()? {
            if !named.contains(&path.to_lowercase()) {
                let name = path.rsplit('/').next().unwrap_or(&path).to_string();
                out.push(json!({"path": path, "name": name, "bytes": bytes, "indexed": indexed}));
            }
        }
        out.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
        Ok(out)
    }

    /// The IFC files under the root: path, bytes, and whether an index is saved beside it.
    fn plain_models(&self) -> OpResult<Vec<(String, u64, bool)>> {
        let mut plain = Vec::new();
        if let Some((base, client)) = self.root.remote() {
            for o in client.list(base).map_err(|e| self.root.hide(e))? {
                if is_model(Path::new(&o.rel)) && !o.rel.starts_with(&format!("{OWN_DIR}/")) {
                    plain.push((o.rel, o.bytes, false));
                }
            }
        }
        let mut dirs = if self.root.is_remote() { Vec::new() } else { vec![self.root.folder().to_path_buf()] };
        while let Some(d) = dirs.pop() {
            let Ok(rd) = fs::read_dir(&d) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                let Ok(ft) = e.file_type() else { continue };
                if ft.is_dir() {
                    if !(d == self.root.folder() && e.file_name() == OWN_DIR) {
                        dirs.push(p);
                    }
                } else if ft.is_file() && is_model(&p) {
                    let rel = client_path(&p.strip_prefix(self.root.folder()).unwrap_or(&p).to_string_lossy());
                    let mut ix = p.clone().into_os_string();
                    ix.push(".ifcx");
                    let bytes = e.metadata().map(|m| m.len()).unwrap_or(0);
                    plain.push((rel, bytes, Path::new(&ix).is_file()));
                }
            }
        }
        Ok(plain)
    }
}
