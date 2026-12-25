//! The served root: a folder, a bucket or container prefix, or a web folder.

use super::paths::{check_rel, is_own, own_folder};
use crate::files::Store;
use crate::remote::{Location, Remote};
use ifcnext_ops::{ErrorCode, OpError, OpResult};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub(super) struct Root {
    /// The served folder (empty for a remote root).
    folder: PathBuf,
    /// A bucket or container prefix, or a web folder, instead of a folder.
    remote: Option<(Location, Remote)>,
}

impl Root {
    /// The root `at` names; see [`super::Workspace::with_credentials`] for `creds`.
    pub(super) fn open(at: &Path, creds: Option<&HashMap<String, String>>) -> io::Result<Root> {
        if let Some(loc) = at.to_str().and_then(Location::parse) {
            let client = match creds {
                Some(c) => Remote::from_vars(|k| c.get(k).cloned()),
                None => Remote::from_env(),
            };
            let client = client.map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e.message))?;
            return Ok(Root { folder: PathBuf::new(), remote: Some((loc, client)) });
        }
        let folder = fs::canonicalize(at)?;
        if !folder.is_dir() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("{} is not a folder", folder.display())));
        }
        Ok(Root { folder, remote: None })
    }

    /// The served folder (empty for a remote root).
    pub(super) fn folder(&self) -> &Path {
        &self.folder
    }

    /// The bucket, container or web folder, when the root is one.
    pub(super) fn remote(&self) -> Option<(&Location, &Remote)> {
        self.remote.as_ref().map(|(base, client)| (base, client))
    }

    pub(super) fn is_remote(&self) -> bool {
        self.remote.is_some()
    }

    /// Whether the root is a web folder: read-only, and it cannot be listed.
    pub(super) fn is_web(&self) -> bool {
        matches!(self.remote, Some((Location::Http(_), _)))
    }

    /// The store the API's files are kept in; `None` for a web folder (read-only).
    pub(super) fn store(&self) -> Option<Store<'_>> {
        match &self.remote {
            None => Some(Store::Local(&self.folder)),
            Some((Location::Http(_), _)) => None,
            Some((base, client)) => Some(Store::Remote(base, client)),
        }
    }

    /// The store, or `forbidden` for a web folder; `doing` names the refused action.
    pub(super) fn store_for(&self, doing: &str) -> OpResult<Store<'_>> {
        self.store().ok_or_else(|| OpError::new(ErrorCode::Forbidden, format!("{doing} needs a folder or a bucket: {} is a web server, read-only", self.display())))
    }

    /// Create the parent folders of `dest` (inside the root) and return the
    /// real parent. Nothing is created unless the deepest existing ancestor is
    /// inside the root: a link (junction, symlink) out of it is refused first,
    /// and so is the server's own folder.
    pub(super) fn make_parent(&self, rel: &str, dest: &Path) -> OpResult<PathBuf> {
        let outside = || OpError::new(ErrorCode::Forbidden, format!("{rel:?} is outside the served folder"));
        let parent = dest.parent().ok_or_else(|| OpError::new(ErrorCode::BadRequest, "bad path"))?;
        if self.is_own(dest) {
            return Err(own_folder());
        }
        let mut existing = parent;
        while fs::symlink_metadata(existing).is_err() {
            existing = existing.parent().ok_or_else(outside)?;
        }
        let real = fs::canonicalize(existing).map_err(|_| outside())?;
        if !real.starts_with(&self.folder) {
            return Err(outside());
        }
        if self.is_own(&real) {
            return Err(own_folder());
        }
        fs::create_dir_all(parent).map_err(|e| OpError::io(e.to_string(), &e))?;
        let real_parent = fs::canonicalize(parent).map_err(|e| OpError::io(e.to_string(), &e))?;
        if !real_parent.starts_with(&self.folder) {
            return Err(outside());
        }
        Ok(real_parent)
    }

    /// An error when `dest`, a file about to be written, or a file of the same
    /// name next to it (`out.bin`, `out.part2.glb`) is a link out of the served
    /// folder or into the server's own: a link is written through. `rel` is
    /// `dest` as the client named it.
    pub(super) fn refuse_link_out(&self, rel: &str, dest: &Path) -> OpResult<()> {
        let (Some(parent), Some(stem)) = (dest.parent(), dest.file_stem()) else { return Ok(()) };
        let stem = stem.to_string_lossy().to_lowercase();
        let links = fs::read_dir(parent).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_symlink()));
        for link in links.filter(|e| e.file_name().to_string_lossy().to_lowercase().starts_with(&stem)) {
            let to = ifcnext_write::atomic::real_path(&link.path());
            // (a link may name a file that does not exist yet)
            let real = fs::canonicalize(&to).ok().or_else(|| Some(fs::canonicalize(to.parent()?).ok()?.join(to.file_name()?)));
            if !real.is_some_and(|r| r.starts_with(&self.folder) && !self.is_own(&r)) {
                return Err(OpError::new(ErrorCode::Forbidden, format!("{rel:?} is a link out of the served folder")));
            }
        }
        Ok(())
    }

    /// Whether `path` (in the served folder) is the server's own folder or in it.
    fn is_own(&self, path: &Path) -> bool {
        path.strip_prefix(&self.folder).is_ok_and(is_own)
    }

    /// Error messages name files relative to the served folder: clients never
    /// see the server's absolute paths.
    pub(super) fn hide_server_path(&self, mut e: OpError) -> OpError {
        if let Some((base, _)) = &self.remote {
            // a URL's redacted query (`?...`) follows the whole path, not the root's
            let base = base.to_string();
            let base = base.strip_suffix("?...").unwrap_or(&base);
            e.message = e.message.replace(&format!("{}/", base.trim_end_matches('/')), "");
            return e;
        }
        let root = self.folder.to_string_lossy().into_owned();
        let plain = self.display();
        for r in [root.as_str(), plain.as_str()] {
            for sep in ["\\", "/"] {
                e.message = e.message.replace(&format!("{r}{sep}"), "");
            }
            e.message = e.message.replace(r, ".");
        }
        e
    }

    /// The served folder, for messages (without the Windows `\\?\` prefix).
    pub(super) fn display(&self) -> String {
        if let Some((base, _)) = &self.remote {
            return base.to_string();
        }
        let s = self.folder.to_string_lossy();
        s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
    }

    /// A client path (relative to the root) to an existing file inside the
    /// root. The server's own folder is as if it were not there.
    pub(super) fn resolve(&self, rel: &str) -> OpResult<PathBuf> {
        let p = self.folder.join(check_rel(rel)?);
        let missing = || OpError::new(ErrorCode::NotFound, format!("no model {rel:?} in the served folder"));
        let real = fs::canonicalize(&p).map_err(|_| missing())?;
        if !real.starts_with(&self.folder) {
            return Err(OpError::new(ErrorCode::Forbidden, format!("{rel:?} is outside the served folder")));
        }
        if self.is_own(&real) {
            return Err(missing());
        }
        if !real.is_file() {
            return Err(OpError::new(ErrorCode::NotFound, format!("{rel:?} is not a file")));
        }
        Ok(real)
    }
}

#[cfg(test)]
mod tests {
    use super::super::Workspace;
    use super::*;
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    #[test]
    fn paths_stay_inside_the_root() {
        let dir = std::env::temp_dir().join(format!("ifcnext_ws_{}", std::process::id()));
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("sub/a.ifc"), "x").unwrap();
        let ws = Workspace::new(&dir, 2).unwrap().local();
        assert!(ws.root.resolve("sub/a.ifc").is_ok());
        assert_eq!(ws.root.resolve("../a.ifc").unwrap_err().code, "forbidden");
        assert_eq!(ws.root.resolve("sub/../../x.ifc").unwrap_err().code, "forbidden");
        assert_eq!(ws.root.resolve("/etc/passwd").unwrap_err().code, "forbidden");
        #[cfg(windows)]
        assert_eq!(ws.root.resolve("C:/Windows/win.ini").unwrap_err().code, "forbidden");
        assert_eq!(ws.root.resolve("sub/missing.ifc").unwrap_err().code, "not_found");
        // `\` is a separator on every platform (on Unix it used to pass as part of a name)
        assert_eq!(ws.root.resolve("sub\\a.ifc").unwrap(), ws.root.resolve("sub/a.ifc").unwrap());
        assert_eq!(check_rel("sub\\a.ifc").unwrap(), Path::new("sub/a.ifc"));
        for bad in ["..\\a.ifc", "..\\..\\x.ifc", "sub\\..\\..\\x.ifc", "./sub/a.ifc", "sub/./a.ifc", "sub//a.ifc", "sub\\\\a.ifc", "sub/", "\\a.ifc", "."] {
            assert_eq!(ws.root.resolve(bad).unwrap_err().code, "forbidden", "{bad}");
        }
        let writable = Workspace::new(&dir, 2).unwrap().with_writes(true).local();
        assert_eq!(writable.upload("..\\..\\x.ifc", &mut &b"ISO-10303-21;END-ISO-10303-21;"[..], 0, None, false).unwrap_err().code, "forbidden");
        assert_eq!(writable.create(&json!({"path": "sub\\..\\..\\x.ifc"})).unwrap_err().code, "forbidden");
        fs::write(dir.join("sub/b.IFC.gz"), "x").unwrap();
        fs::write(dir.join("sub/c.gz"), "x").unwrap();
        let listed = ws.list().unwrap();
        assert_eq!(listed["models"].as_array().unwrap().iter().map(|m| m["path"].as_str().unwrap()).collect::<Vec<_>>(), ["sub/a.ifc", "sub/b.IFC.gz"]);
        let _ = fs::remove_dir_all(&dir);
    }

    /// A remote root joins the client path into a URL or key: `..` (also
    /// spelled with `\`), `.` and empty parts are refused before any request,
    /// so nothing outside the root can be fetched (another path on the host,
    /// another bucket or container).
    #[test]
    fn remote_paths_stay_inside_the_root() {
        let model = fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../ifcnext-core/tests/data/wall_opening.ifc")).unwrap();
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let addr = server.server_addr().to_ip().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for req in server.incoming_requests() {
                let url = req.url().to_string();
                log.lock().unwrap().push(format!("{} {url}", req.method()));
                let r = match url.split('?').next().unwrap() {
                    "/m/sub/a.ifc" => tiny_http::Response::from_data(model.clone()).with_header(tiny_http::Header::from_bytes("ETag", "\"1\"").unwrap()),
                    _ => tiny_http::Response::from_data(b"secret".to_vec()),
                };
                let _ = req.respond(r);
            }
        });
        let ws = Workspace::new(Path::new(&format!("http://{addr}/m/?sig=SECRETSIGNATURE")), 2).unwrap().local();
        assert!(ws.model("sub\\a.ifc").is_ok());
        for bad in ["..\\..\\x.ifc", "sub\\..\\..\\x.ifc", "../x.ifc", "./sub/a.ifc", "sub//a.ifc", "..%2Fx.ifc/..", "/x.ifc"] {
            let e = ws.model(bad).err().unwrap();
            assert_eq!(e.code, "forbidden", "{bad}");
            assert!(!e.message.contains("SECRET"), "{}", e.message);
        }
        let seen = seen.lock().unwrap();
        assert!(!seen.is_empty() && seen.iter().all(|s| s.ends_with(" /m/sub/a.ifc?sig=SECRETSIGNATURE")), "{seen:?}");
        // object storage roots: refused before any request is made
        for root in ["s3://bkt/p", "az://acc/models/p"] {
            let ws = Workspace::new(Path::new(root), 2).unwrap().local();
            for bad in ["..\\other\\x.ifc", "..\\..\\x.ifc", "sub/../../x.ifc"] {
                assert_eq!(ws.model(bad).err().unwrap().code, "forbidden", "{root} {bad}");
            }
        }
    }
}
