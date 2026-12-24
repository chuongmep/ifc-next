//! `ifcnext upgrade`, from a mirror on this computer.
#![cfg(any(windows, target_os = "linux"))]

mod common;

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Output;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const PROGRAM: &str = if cfg!(windows) { "ifcnext.exe" } else { "ifcnext" };

/// An archive as the releases have it, with `program` (stored, not compressed).
fn archive(program: &[u8]) -> Vec<u8> {
    let n = |x: usize| (x as u32).to_le_bytes();
    if cfg!(windows) {
        let name = PROGRAM.as_bytes();
        let sizes = [&[0u8; 4][..], &n(program.len()), &n(program.len()), &[name.len() as u8, 0, 0, 0]].concat();
        let local = [&b"PK\x03\x04"[..], &[0u8; 10], &sizes, name, program].concat();
        let central = [&b"PK\x01\x02"[..], &[0u8; 12], &sizes, &[0u8; 14], name].concat();
        let end = [&b"PK\x05\x06"[..], &[0, 0, 0, 0, 1, 0, 1, 0], &n(central.len()), &n(local.len()), &[0, 0]].concat();
        return [local, central, end].concat();
    }
    let mut tar = vec![0u8; 512];
    tar[..PROGRAM.len()].copy_from_slice(PROGRAM.as_bytes());
    tar[124..135].copy_from_slice(format!("{:011o}", program.len()).as_bytes());
    tar[156] = b'0';
    tar.extend_from_slice(program);
    tar.resize(tar.len().next_multiple_of(512) + 1024, 0);
    let mut gz = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
    std::io::Write::write_all(&mut gz, &tar).unwrap();
    gz.finish().unwrap()
}

/// Serve the release `version` with `program`; `sum` is what its list says of the archive.
fn mirror(version: &str, program: &[u8], sum: Option<&str>) -> String {
    let arch = if cfg!(target_arch = "x86_64") { "x64" } else { "arm64" };
    let file = format!("ifcnext-cli-{version}-{}", if cfg!(windows) { format!("win-{arch}.zip") } else { format!("linux-{arch}.tar.gz") });
    let archive = archive(program);
    let hash: String = Sha256::digest(&archive).iter().map(|b| format!("{b:02x}")).collect();
    let sums = format!("{}  other.zip\n{}  {file}\n", "0".repeat(64), sum.unwrap_or(&hash));
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let url = format!("http://{}", server.server_addr());
    std::thread::spawn(move || {
        for r in server.incoming_requests() {
            let body = match r.url().trim_start_matches('/') {
                "SHA256SUMS.txt" => sums.clone().into_bytes(),
                f if f == file => archive.clone(),
                _ => {
                    let _ = r.respond(tiny_http::Response::empty(404));
                    continue;
                }
            };
            let _ = r.respond(tiny_http::Response::from_data(body));
        }
    });
    url
}

/// An installed program that can be told from the one of the mirror.
fn installed(tag: &str) -> (PathBuf, Vec<u8>) {
    let dir = std::env::temp_dir().join(format!("ifcnext_upgrade_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join(PROGRAM);
    std::fs::copy(env!("CARGO_BIN_EXE_ifcnext"), &exe).unwrap();
    let mut f = std::fs::File::options().append(true).open(&exe).unwrap();
    std::io::Write::write_all(&mut f, b"old").unwrap();
    drop(f);
    let old = std::fs::read(&exe).unwrap();
    (exe, old)
}

fn upgrade(exe: &Path, mirror: &str, args: &[&str]) -> (Output, serde_json::Value) {
    let o = std::process::Command::new(exe).env("IFCNEXT_DOWNLOAD", mirror).env("NO_PROXY", "127.0.0.1").args(["-f", "json", "upgrade"]).args(args).output().unwrap();
    let text = if o.status.success() { &o.stdout } else { &o.stderr };
    let v = serde_json::from_slice(text).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(text)));
    (o, v)
}

fn files(exe: &Path) -> usize {
    std::fs::read_dir(exe.parent().unwrap()).unwrap().count()
}

#[test]
fn the_program_replaces_itself() {
    let new = std::fs::read(env!("CARGO_BIN_EXE_ifcnext")).unwrap();
    let (exe, old) = installed("works");
    let url = mirror(VERSION, &new, None);
    // the version it has: nothing to do
    let (_, v) = upgrade(&exe, &url, &[]);
    assert_eq!((&v["installed"], &v["update_available"], &v["version"]), (&false.into(), &false.into(), &VERSION.into()));
    assert!(std::fs::read(&exe).unwrap() == old);
    let (_, v) = upgrade(&exe, &url, &["--force"]);
    assert_eq!(v["installed"], true, "{v}");
    assert!(std::fs::read(&exe).unwrap() == new);
    let says = std::process::Command::new(&exe).arg("--version").output().unwrap();
    assert_eq!(String::from_utf8_lossy(&says.stdout).trim(), format!("ifcnext {VERSION}"));
    // (a temporary folder on another disk: the old one stays beside it)
    assert!(files(&exe) <= 2);
    let _ = std::fs::remove_dir_all(exe.parent().unwrap());
}

#[test]
fn a_bad_release_changes_nothing() {
    let new = std::fs::read(env!("CARGO_BIN_EXE_ifcnext")).unwrap();
    let (exe, old) = installed("bad");
    let newer = mirror("99.0.0", &new, None);
    let (_, v) = upgrade(&exe, &newer, &["--check"]);
    assert_eq!((&v["installed"], &v["update_available"], &v["version"]), (&false.into(), &true.into(), &"99.0.0".into()));
    let not_the_same = mirror("99.0.0", &new, Some(&"1".repeat(64)));
    let not_a_program = mirror("99.0.0", b"#!/nothing\n", None);
    for (url, args, why) in [
        (&newer, &[][..], "does not run here"), // it says that it is another version
        (&not_the_same, &[], "is not what the release holds"),
        (&not_a_program, &[], "does not run here"),
        (&newer, &["98.0.0"], "not listed"),
        (&newer, &["../x"], "is not a version"),
        (&"http://127.0.0.1:1".to_string(), &[], "cannot reach"),
        (&"file:///x".to_string(), &[], "must be"),
    ] {
        let (o, v) = upgrade(&exe, url, args);
        assert_eq!(o.status.code(), Some(2));
        assert!(v["error"]["message"].as_str().unwrap().contains(why), "{v}");
        assert!(std::fs::read(&exe).unwrap() == old && files(&exe) == 1, "{why}");
    }
    let _ = std::fs::remove_dir_all(exe.parent().unwrap());
}
