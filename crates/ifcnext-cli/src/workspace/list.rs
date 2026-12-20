//! The list of models: the files the API wrote and the IFC files of the root.

use super::paths::{client_path, is_model, is_own, OWN_DIR};
use super::store::version_json;
use super::Session;
use crate::access::{self, Access};
use crate::remote::LIST_MAX;
use ifcnext_ops::OpResult;
use serde_json::{json, Value as Json};
use std::fs;
use std::path::Path;

/// An IFC file under the root: its path, its bytes, whether an index is saved beside it.
type PlainModel = (String, u64, bool);

impl Session {
    /// The models (see [`Session::list_query`]), every one up to 1000.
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
        let (mut all, cut) = self.all_models()?;
        all.retain(|m| {
            let path = m["path"].as_str().unwrap_or_default();
            let created = m["created_at"].as_str();
            self.caller.may_access(path, Access::Read)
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
        if cut {
            out["note"] = json!(cut_note());
        }
        Ok(out)
    }

    /// How many models of project `id` the caller may read.
    pub fn models_in(&self, id: &str) -> OpResult<usize> {
        Ok(Self::count_in(&self.readable_paths()?.0, id))
    }

    /// The paths (lower case) of the models the caller may read, and whether
    /// some may be missing (see [`LIST_MAX`]).
    pub fn readable_paths(&self) -> OpResult<(Vec<String>, bool)> {
        let (all, cut) = self.all_models()?;
        Ok((all.iter().filter_map(|m| m["path"].as_str()).filter(|p| self.caller.may_access(p, Access::Read)).map(str::to_lowercase).collect(), cut))
    }

    /// How many of `paths` ([`Session::readable_paths`]) are in project `id`.
    pub fn count_in(paths: &[String], id: &str) -> usize {
        let prefix = format!("{id}/");
        paths.iter().filter(|p| p.starts_with(&prefix)).count()
    }

    /// Every model: the latest version of each file the API wrote (with its
    /// `id`, `version` and `created`), then the IFC files (`.ifc`, `.ifc.gz`)
    /// under the root (recursively) that no such file hides; sorted by path.
    /// Also whether the listing of a bucket was cut (see [`LIST_MAX`]).
    fn all_models(&self) -> OpResult<(Vec<Json>, bool)> {
        if self.root.is_web() {
            return Ok((Vec::new(), false));
        }
        let mut out = Vec::new();
        let mut named = std::collections::HashSet::new();
        if let Some(st) = self.root.store() {
            for m in self.files.latest(st).map_err(|e| self.hide_server_paths(e))? {
                named.insert(m.path.to_lowercase());
                let mut v = version_json(&m);
                v["indexed"] = json!(false);
                out.push(v);
            }
        }
        let (plain, cut) = self.plain_models()?;
        for (path, bytes, indexed) in plain {
            if !named.contains(&path.to_lowercase()) {
                let name = path.rsplit('/').next().unwrap_or(&path).to_string();
                out.push(json!({"path": path, "name": name, "bytes": bytes, "indexed": indexed}));
            }
        }
        out.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
        Ok((out, cut))
    }

    /// The IFC files under the root. Also whether the listing of a bucket was cut.
    fn plain_models(&self) -> OpResult<(Vec<PlainModel>, bool)> {
        let mut plain = Vec::new();
        let mut cut = false;
        if let Some((base, client)) = self.root.remote() {
            let objects;
            (objects, cut) = client.list(base, OWN_DIR).map_err(|e| self.hide_server_paths(e))?;
            if cut {
                log::warn!(target: "ifcnext::http", "{}", cut_note());
            }
            for o in objects {
                if is_model(Path::new(&o.rel)) && !is_own(Path::new(&o.rel)) {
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
                    if !(d == self.root.folder() && is_own(Path::new(&e.file_name()))) {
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
        Ok((plain, cut))
    }
}

/// Said with a list that may miss models.
fn cut_note() -> String {
    format!("the bucket holds more than {LIST_MAX} objects: models after the first {LIST_MAX} are not listed (they can be opened by their path)")
}

#[cfg(test)]
mod tests {
    use crate::access;
    use crate::remote::{test_bucket, test_listing};
    use crate::workspace::Workspace;
    use serde_json::json;
    use std::path::Path;

    /// The server's own files do not use up the listing of a bucket, and a
    /// listing cut short says so: a project is not deleted as empty then.
    #[test]
    fn long_listings_of_a_bucket() {
        // more than the most objects listed, own files first as a bucket sorts them
        let own: Vec<String> = (0..100_001).map(|i| format!("p/.ifcnext/files/{i}")).collect();
        let many: Vec<String> = (0..100_001).map(|i| format!("p/m/{i:06}.txt")).collect();
        let with_model = test_listing(&[own.as_slice(), &["p/hall/a.ifc".to_string()]].concat());
        let cut = test_listing(&many);
        let vars = test_bucket(move |_, url| match url {
            u if u.contains("prefix=p%2F&") || u.ends_with("prefix=p%2F") => (200, if u.starts_with("/cut") { cut.clone() } else { with_model.clone() }),
            u if u.contains("list-type") && u.contains("projects") => (200, test_listing(&["p/.ifcnext/projects/hall.json".to_string()])),
            u if u.contains("list-type") => (200, test_listing(&[])),
            _ => (200, json!({"id": "hall"}).to_string()),
        });
        let open = |root: &str| Workspace::with_credentials(Path::new(root), 1, Some(&vars)).unwrap().local();
        let listed = open("s3://bkt/p").list().unwrap();
        assert_eq!(listed["models"][0]["path"], "hall/a.ifc");
        assert!(listed.get("note").is_none(), "{}", listed["note"]);

        let ws = open("s3://cut/p");
        assert!(ws.list().unwrap()["note"].as_str().is_some_and(|n| n.contains("100000")));
        let e = access::delete_project(&ws, "hall", false).unwrap_err();
        assert_eq!(e.code, "conflict", "{}", e.message);
    }
}
