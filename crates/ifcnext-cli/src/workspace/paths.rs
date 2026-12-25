//! Client paths: what is a safe one, and what names a model.

use ifcnext_ops::{ErrorCode, OpError, OpResult};
use std::path::{Component, Path, PathBuf};

/// The folder of the files the API writes, skipped when the root is listed.
pub(super) const OWN_DIR: &str = ".ifcnext";

/// A client path made safe, the same on every platform: `\` is read as `/`
/// (a Windows client's separator; on Unix it would otherwise be part of a
/// name, and become a separator again in a remote root's URL); the path is
/// relative, with no empty, `.` or `..` part and no root or drive, and has
/// no names Windows treats specially: `:` (alternate data streams), device
/// names (`CON`, `NUL`, `COM1`, ... with any extension) and names ending in
/// `.` or a space. The result is `/`-separated.
pub(super) fn check_rel(rel: &str) -> OpResult<PathBuf> {
    let norm = client_path(rel);
    let p = Path::new(&norm);
    if norm.split('/').any(|s| matches!(s, "" | "." | "..")) || !p.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(OpError::new(ErrorCode::Forbidden, format!("model paths are relative to the served folder, without '..', '.' or empty parts: {rel:?}")));
    }
    if let Some(c) = rel.chars().find(|c| matches!(c, ':' | '<' | '>' | '"' | '|' | '?' | '*') || c.is_control()) {
        return Err(OpError::new(ErrorCode::BadRequest, format!("{rel:?}: file names cannot contain {c:?}")));
    }
    for c in p.components() {
        let Component::Normal(name) = c else { continue };
        let name = name.to_string_lossy();
        if name.ends_with(['.', ' ']) {
            return Err(OpError::new(ErrorCode::BadRequest, format!("{rel:?}: file and folder names cannot end in '.' or a space")));
        }
        let stem = name.split('.').next().unwrap_or("").trim_end_matches(' ').to_ascii_uppercase();
        let numbered = |d: &str| stem.strip_prefix(d).is_some_and(|n| n.chars().count() == 1 &&matches!(n.chars().next(), Some('1'..='9' | '\u{b9}' | '\u{b2}' | '\u{b3}')));
        if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") || numbered("COM") || numbered("LPT") {
            return Err(OpError::new(ErrorCode::BadRequest, format!("{rel:?}: {name:?} is a reserved device name on Windows")));
        }
    }
    Ok(PathBuf::from(norm))
}

/// Whether `rel` (below the root) is the server's own folder or in it. Without
/// case, as Windows and macOS compare names. A path of a local root is asked
/// again once it is real ([`super::root::Root::resolve`]): a link or a short
/// Windows name (`IFCNEX~1`) may lead there too.
pub(super) fn is_own(rel: &Path) -> bool {
    rel.components().next().is_some_and(|c| c.as_os_str().eq_ignore_ascii_case(OWN_DIR))
}

/// Whether `p` names an .ifc file (any case).
pub(super) fn is_ifc(p: &Path) -> bool {
    p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ifc"))
}

/// Whether `p` names a model to list: `.ifc`, or `.ifc.gz` and `.ifczip` (opened unpacked).
pub(super) fn is_model(p: &Path) -> bool {
    let ends = |x: &str| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(x));
    is_ifc(p) || ends("ifczip") || (ends("gz") && is_ifc(Path::new(p.file_stem().unwrap_or_default())))
}

/// The name of a model to write: a safe client path (see [`check_rel`])
/// ending in `.ifc`, `/`-separated, outside the server's own folder.
pub(super) fn model_path(rel: &str) -> OpResult<String> {
    let p = check_rel(rel)?;
    if !is_ifc(&p) {
        return Err(OpError::new(ErrorCode::BadRequest, format!("{}: models are .ifc files", client_path(rel))));
    }
    if is_own(&p) {
        return Err(own_folder());
    }
    Ok(client_path(&p.to_string_lossy()))
}

pub(super) fn own_folder() -> OpError {
    OpError::new(ErrorCode::Forbidden, format!("{OWN_DIR}/ is the server's own folder"))
}

/// A path as clients see it: relative to the root, with `/` separators.
pub(super) fn client_path(rel: &str) -> String {
    rel.replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::super::explain_write_error;
    use super::*;

    #[test]
    fn windows_special_names_are_refused() {
        for ok in ["a.ifc", "a+b.ifc", "sub/x.ifc", "console.ifc", "com10.ifc", "COM.ifc", "nul_x.ifc", ".hidden.ifc", "a b.ifc"] {
            assert!(check_rel(ok).is_ok(), "{ok}");
        }
        for bad in ["a.ifc:evil.ifc", "CON", "con.ifc", "NUL.tar.ifc", "sub/aux/x.ifc", "Com1.ifc", "lpt9.ifc", "COM\u{b9}.ifc", "conin$.ifc", "nul .ifc", "x.ifc.", "x.ifc ", "dir./x.ifc", "dir /x.ifc", "a?.ifc", "a*.ifc", "a|b.ifc", "a\u{1}.ifc"] {
            assert_eq!(check_rel(bad).unwrap_err().code, "bad_request", "{bad}");
        }
        // the numbers are the system's: 5 is a disk error on Linux, 13 is no permission error on Windows
        assert_eq!(explain_write_error(OpError::new(ErrorCode::Io, "Access is denied. (os error 5)")).code, if cfg!(windows) { "conflict" } else { "io" });
        assert_eq!(explain_write_error(OpError::new(ErrorCode::Io, "disk full (os error 112)")).code, "io");
        let denied = explain_write_error(OpError::new(ErrorCode::Io, "Permission denied (os error 13)"));
        assert_eq!(denied.code, if cfg!(windows) { "io" } else { "forbidden" });
        assert!(cfg!(windows) || denied.message.contains("IFCNEXT_USER"), "{}", denied.message);
        assert_eq!(explain_write_error(OpError::new(ErrorCode::BadRequest, "(os error 5)")).code, "bad_request");
    }
}
