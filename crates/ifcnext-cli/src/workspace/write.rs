//! `create` and `edit`: writing a model as a new file of the store.

use super::paths::{client_path, is_ifc, is_model, model_path};
use super::{model_arg, Session};
use crate::access::Access;
use crate::files::{self, Expect, Store};
use ifcnext_ops::{ops, ErrorCode, OpError, OpResult};
use serde_json::{json, Value as Json};
use std::fs;
use std::path::PathBuf;

/// Changed statements a dry run lists (all are counted).
const CHANGES_SHOWN: usize = 50;

impl Session {
    /// Whether `args` ask for a dry run (`"dry_run": true`): always, when the
    /// server only does those. Then `false` is refused, not ignored.
    pub(super) fn wants_dry_run(&self, args: &Json, doing: &str) -> OpResult<bool> {
        let asked = match args.get("dry_run") {
            None | Some(Json::Null) => None,
            Some(v) => Some(v.as_bool().ok_or_else(|| OpError::new(ErrorCode::BadRequest, "\"dry_run\" must be true or false"))?),
        };
        if self.is_dry_run_only() && asked != Some(false) {
            return Ok(true);
        }
        self.require_writable(doing)?;
        Ok(asked == Some(true))
    }

    /// `forbidden` unless writes are on; `doing` names the refused action.
    pub(super) fn require_writable(&self, doing: &str) -> OpResult<()> {
        if self.writable {
            return Ok(());
        }
        Err(OpError::new(ErrorCode::Forbidden, format!("{doing} files is disabled on this server (ifcnext serve --allow-write or IFCNEXT_ALLOW_WRITE=true; ifcnext mcp --allow-write)")))
    }

    /// Write a new IFC model named `path` from writer options plus `ops`
    /// (see `ifcnext_write::json::build`), as a new file. A path that names a
    /// model already is refused unless `"overwrite": true` (a new version).
    pub fn create(&self, args: &Json) -> OpResult<Json> {
        let dry_run = self.wants_dry_run(args, "creating")?;
        let st = self.root.store_for("creating models")?;
        let rel = args.get("path").and_then(Json::as_str).ok_or_else(|| OpError::new(ErrorCode::BadRequest, "missing string argument \"path\" (e.g. \"new/house.ifc\")"))?;
        let path = model_path(rel)?;
        self.caller.require_access(&path, Access::Write)?;
        let overwrite = args.get("overwrite").and_then(Json::as_bool).unwrap_or(false);
        if !overwrite {
            self.refuse_existing(&path, "pass \"overwrite\": true")?;
        }
        let mut spec = args.clone();
        if let Some(m) = spec.as_object_mut() {
            for k in ["op", "path", "overwrite", "model", "dry_run"] {
                m.remove(k);
            }
        }
        if dry_run {
            let mut out = ops::write::preview(&spec)?;
            out["model"] = json!(path);
            out["dry_run"] = json!(true);
            return Ok(out);
        }
        let tmp = self.files.temp(st).map_err(|e| self.hide_server_paths(e))?;
        let out = ops::write::create_at(&tmp, &spec, true).map_err(|e| self.hide_server_paths(e));
        self.add_written(st, &path, tmp, out, if overwrite { Expect::Any } else { Expect::New })
    }

    /// Add the model just written to `tmp` as the next version of `path`; the
    /// reply is `out` (the writer's report), naming the new file.
    fn add_written(&self, st: Store, path: &str, tmp: PathBuf, out: OpResult<Json>, expect: Expect) -> OpResult<Json> {
        let mut out = match out {
            Ok(o) => o,
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                return Err(e);
            }
        };
        let received = self.files.receive_written_file(st, tmp.clone()).inspect_err(|_| {
            let _ = fs::remove_file(&tmp);
        });
        let received = received.map_err(|e| self.hide_server_paths(e))?;
        let meta = self.files.add(st, path, received, expect).map_err(|e| self.hide_server_paths(e))?;
        out["path"] = json!(meta.path);
        out["model"] = json!(meta.path);
        out["id"] = json!(meta.id);
        out["version"] = json!(meta.version);
        Ok(out)
    }

    /// `exists` when `path` names a model already (a file the API wrote, or
    /// one in the folder).
    pub(super) fn refuse_existing(&self, path: &str, how: &str) -> OpResult<()> {
        let st = self.root.store_for("writing models")?;
        let plain = !self.root.is_remote() && self.root.resolve(path).is_ok();
        if plain || self.files.find(st, path).map_err(|e| self.hide_server_paths(e))?.is_some() {
            return Err(OpError::new(ErrorCode::Exists, format!("{path} exists; {how} to add a new version")));
        }
        Ok(())
    }

    /// Edit the model `model` (a path or a file id) with `ops` (see
    /// `ifcnext_edit::json`). A failing operation writes nothing; a model
    /// named by `output` is kept unless `"overwrite": true`.
    ///
    /// The result is a new file: the next version of the model's path, or of
    /// `output`. The model edited is not changed.
    ///
    /// Edits of one path run one after the other, each on the version before
    /// it. A version added meanwhile in another way (an upload, another server
    /// sharing the store) is a `conflict`: the edit was not made on it. A model
    /// named by its id is that version, also when it is no longer the latest.
    pub fn edit(&self, args: &Json) -> OpResult<Json> {
        let dry_run = self.wants_dry_run(args, "editing")?;
        let st = self.root.store_for("editing models")?;
        let rel = model_arg(args)?;
        if !files::is_id(rel) {
            self.caller.require_access(rel, Access::Read)?;
        }
        // the next version of the model it is made from, not of another path or of a given version
        let output = args.get("output").and_then(Json::as_str);
        let in_place = !dry_run && !files::is_id(rel) && output.is_none_or(|o| files::same_path(o, rel));
        let _editing = in_place.then(|| self.files.start_edit(rel));
        if in_place {
            // the latest version may be one another server added
            self.files.refresh(st, true).map_err(|e| self.hide_server_paths(e))?;
        }
        let mut base = None;
        let (input, path) = match self.files.find(st, rel).map_err(|e| self.hide_server_paths(e))? {
            Some(m) => {
                self.caller.require_access(&m.path, Access::Read)?;
                base = Some(m.id.clone());
                (self.files.unpacked_file(st, &m).map_err(|e| self.hide_server_paths(e))?, m.path)
            }
            None if self.root.is_remote() => return Err(OpError::new(ErrorCode::BadRequest, format!("{rel}: only models added through the API (an upload, create or edit) can be edited in {}", self.root.display()))),
            None => (self.root.resolve(rel)?, client_path(rel)),
        };
        // only plain .ifc models are edited: the editor reads the file as it is
        if !is_ifc(&input) {
            let why = if is_model(&input) { "a packed model (.ifc.gz, .ifczip) is served read-only: unpack it to a .ifc to edit it" } else { "only .ifc models can be edited" };
            return Err(OpError::new(ErrorCode::BadRequest, format!("{}: {why}", client_path(rel))));
        }
        let path = model_path(&path)?;
        let (path, expect) = match output {
            Some(o) => {
                let o = model_path(o)?;
                // first: whether a model out of its scope exists is not the caller's to know
                self.caller.require_access(&o, Access::Write)?;
                let only_new = !args.get("overwrite").and_then(Json::as_bool).unwrap_or(false);
                if only_new {
                    self.refuse_existing(&o, "pass \"overwrite\": true")?;
                }
                (o, if only_new { Expect::New } else { Expect::Any })
            }
            None => (path, Expect::Any),
        };
        let expect = if in_place { Expect::Latest(base.as_deref()) } else { expect };
        self.caller.require_access(&path, Access::Write)?;
        if dry_run {
            let mut out = ops::edit::preview_at(&input, args, CHANGES_SHOWN).map_err(|e| self.hide_server_paths(e))?;
            out["model"] = json!(path);
            out["dry_run"] = json!(true);
            return Ok(out);
        }
        let tmp = self.files.temp(st).map_err(|e| self.hide_server_paths(e))?;
        let out = ops::edit::edit_at(&input, Some(&tmp), args, true).map_err(|e| self.hide_server_paths(e));
        self.add_written(st, &path, tmp, out, expect)
    }
}
