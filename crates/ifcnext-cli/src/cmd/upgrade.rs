//! `ifcnext upgrade`: replace this program with a release from GitHub, as
//! `install.sh` and `install.ps1` put it there: the archive for this system,
//! checked against the release's `SHA256SUMS.txt`. The new program has to run
//! before it takes the place of the old one. Nothing asks for a new version
//! unless this command is given.

use super::Ctx;
use crate::error::{CommandResult, Fail};
use crate::output::Out;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const RELEASES: &str = "https://github.com/chuongmep/ifc-next/releases";
const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// An archive is about 6 MB, the program in it about 15 MB. A debug build, which the
/// tests install, is over 200 MB on Linux.
const MOST: u64 = if cfg!(debug_assertions) { 2 << 30 } else { 200 << 20 };
const PROGRAM: &str = if cfg!(windows) { "ifcnext.exe" } else { "ifcnext" };

pub fn run(cx: &Ctx, version: Option<&str>, check: bool, force: bool) -> CommandResult {
    let source = Source::from_env()?;
    let wanted = match version {
        Some(v) => v.trim_start_matches('v').to_string(),
        None => source.latest()?,
    };
    let order = compare(&wanted, CURRENT).ok_or_else(|| Fail::input(format!("{wanted:?} is not a version such as 0.6.0")))?;
    // an older version only when it is asked for by name
    let differs = if version.is_some() { order != Ordering::Equal } else { order == Ordering::Greater };
    let exe = own_path()?;
    let installs = !check && (differs || force);
    if installs {
        if let Some(how) = managed(&exe).filter(|_| !force) {
            return Err(Fail::input(format!("{} {how} (--force replaces it all the same)", exe.display())));
        }
        if cx.fmt == crate::cli::Format::Text {
            eprintln!("Downloading ifcnext {wanted} for {}", platform()?);
        }
        let program = source.program(&wanted)?;
        install(&program, &exe, &wanted)?;
    }
    let mut out = Out::new(cx.fmt);
    if out.machine() {
        out.doc(&json!({"current": CURRENT, "version": wanted, "update_available": !installs && differs, "installed": installs, "path": exe.display().to_string()}))?;
    } else if installs {
        out.line(&format!("ifcnext {CURRENT} -> {wanted}: {}", exe.display()))?;
        out.line("Programs that are running (serve, mcp) use it once they are started again.")?;
    } else if differs {
        out.line(&format!("ifcnext {wanted} is available (this is {CURRENT}): run `ifcnext upgrade{}`", version.map(|_| format!(" {wanted}")).unwrap_or_default()))?;
    } else {
        out.line(&format!("ifcnext {CURRENT} is up to date"))?;
    }
    std::io::Write::flush(&mut out.w)?;
    Ok(ExitCode::SUCCESS)
}

/// Numbers and pre-release parts of `1.2.3-rc.1`.
fn parse(v: &str) -> Option<([u64; 3], Vec<&str>)> {
    let (numbers, pre) = v.split_once('-').map_or((v, None), |(n, p)| (n, Some(p)));
    let numbers: Vec<u64> = numbers.split('.').map(|n| if n.bytes().all(|b| b.is_ascii_digit()) { n.parse().ok() } else { None }).collect::<Option<_>>()?;
    let pre: Vec<&str> = pre.map(|p| p.split('.').collect()).unwrap_or_default();
    // (it becomes part of a URL)
    let plain = |p: &&str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    pre.iter().all(plain).then_some((numbers.try_into().ok()?, pre))
}

/// Versions in the order of semver; `None` when one is none.
fn compare(a: &str, b: &str) -> Option<Ordering> {
    let ((na, pa), (nb, pb)) = (parse(a)?, parse(b)?);
    let part = |x: &str, y: &str| match (x.parse::<u64>(), y.parse::<u64>()) {
        (Ok(x), Ok(y)) => x.cmp(&y),
        (Ok(_), Err(_)) => Ordering::Less,
        (Err(_), Ok(_)) => Ordering::Greater,
        _ => x.cmp(y),
    };
    let pre = || match (pa.is_empty(), pb.is_empty()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        _ => pa.iter().zip(&pb).map(|(x, y)| part(x, y)).find(|o| o.is_ne()).unwrap_or(pa.len().cmp(&pb.len())),
    };
    Some(na.cmp(&nb).then_with(pre))
}

/// The name of this system in the names of the archives.
fn platform() -> Result<&'static str, Fail> {
    Ok(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "win-x64",
        ("windows", "aarch64") => "win-arm64",
        ("linux", "x86_64") => "linux-x64",
        ("linux", "aarch64") => "linux-arm64",
        ("macos", "x86_64") => "osx-x64",
        ("macos", "aarch64") => "osx-arm64",
        (os, arch) => return Err(Fail::input(format!("there is no release for {os} on {arch}: build it with `cargo install ifcnext-cli`"))),
    })
}

/// Where this program is; not the link that was called.
fn own_path() -> Result<PathBuf, Fail> {
    let exe = std::env::current_exe()?;
    // (on Windows that would only add `\\?\`)
    Ok(if cfg!(unix) { exe.canonicalize()? } else { exe })
}

/// What to do instead when something else looks after the program at `exe`.
fn managed(exe: &Path) -> Option<&'static str> {
    let path = exe.to_string_lossy().replace('\\', "/").to_lowercase();
    let has = |part: &str| path.contains(part);
    if has("/.cargo/bin/") {
        Some("was installed by Cargo: run `cargo install ifcnext-cli`")
    } else if has("/target/release/") || has("/target/debug/") {
        Some("was built from source: build it again")
    } else if has("/cellar/") || has("/nix/store/") || path.starts_with("/usr/bin/") {
        Some("belongs to a package manager: upgrade it with that")
    } else if cfg!(target_os = "linux") && Path::new("/.dockerenv").exists() {
        Some("is part of a container: pull the new image")
    } else {
        None
    }
}

/// Where releases come from.
struct Source {
    agent: ureq::Agent,
    /// `IFCNEXT_DOWNLOAD`: the files of one release elsewhere.
    mirror: Option<String>,
}

impl Source {
    fn from_env() -> Result<Source, Fail> {
        let mirror = std::env::var("IFCNEXT_DOWNLOAD").ok().filter(|m| !m.is_empty()).map(|m| m.trim_end_matches('/').to_string());
        if mirror.as_ref().is_some_and(|m| !m.starts_with("https://") && !m.starts_with("http://")) {
            return Err(Fail::input("IFCNEXT_DOWNLOAD must be an http:// or https:// URL"));
        }
        Ok(Source { agent: crate::remote::agent(true), mirror })
    }

    /// The latest release: where `/releases/latest` leads (the API has a limit
    /// per address); of a mirror, the version it holds.
    fn latest(&self) -> Result<String, Fail> {
        if self.mirror.is_some() {
            let sums = self.sums("")?;
            let end = format!("-{}", archive_end()?);
            let found = sums.lines().find_map(|l| file_of(l)?.strip_prefix("ifcnext-cli-")?.strip_suffix(end.as_str()));
            return found.map(str::to_string).ok_or_else(|| Fail::input("the mirror has no ifcnext for this system"));
        }
        let url = format!("{RELEASES}/latest");
        let r = self.agent.head(&url).call().map_err(|e| offline(&url, &e))?;
        let to = r.headers().get("location").and_then(|l| l.to_str().ok());
        let version = to.and_then(|l| l.rsplit_once("/tag/v")).map(|(_, v)| v.to_string());
        version.ok_or_else(|| failed(format!("{url} names no release (HTTP {})", r.status().as_u16())))
    }

    fn url(&self, version: &str, file: &str) -> String {
        match &self.mirror {
            Some(m) => format!("{m}/{file}"),
            None => format!("{RELEASES}/download/v{version}/{file}"),
        }
    }

    fn sums(&self, version: &str) -> Result<String, Fail> {
        let bytes = self.get(&self.url(version, "SHA256SUMS.txt"))?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// The program of a release, checked.
    fn program(&self, version: &str) -> Result<Vec<u8>, Fail> {
        let file = format!("ifcnext-cli-{version}-{}", archive_end()?);
        let sums = self.sums(version)?;
        let want = sums.lines().find(|l| file_of(l) == Some(&file)).and_then(|l| l.split_whitespace().next());
        let want = want.ok_or_else(|| failed(format!("{file} is not listed in the SHA256SUMS.txt of the release")))?;
        let archive = self.get(&self.url(version, &file))?;
        let got = crate::hex::encode(&Sha256::digest(&archive));
        if !got.eq_ignore_ascii_case(want) {
            return Err(failed(format!("{file} is not what the release holds (its SHA-256 is {got}, not {want}): nothing was changed")));
        }
        let program = if file.ends_with(".zip") { from_zip(&archive) } else { from_tar_gz(&archive) };
        program.ok_or_else(|| failed(format!("there is no {PROGRAM} in {file}")))
    }

    fn get(&self, url: &str) -> Result<Vec<u8>, Fail> {
        let mut at = url.to_string();
        for _ in 0..6 {
            let mut r = self.agent.get(&at).call().map_err(|e| offline(url, &e))?;
            let status = r.status();
            if status.is_redirection() {
                let to = r.headers().get("location").and_then(|l| l.to_str().ok()).and_then(|l| url::Url::parse(&at).ok()?.join(l).ok());
                // GitHub leads to its storage; never from https to http
                let to = to.filter(|t| t.scheme() == "https" || at.starts_with("http://")).ok_or_else(|| failed(format!("{url} leads nowhere")))?;
                at = to.into();
                continue;
            }
            if !status.is_success() {
                let none = if status == 404 { ": there is no such release for this system" } else { "" };
                return Err(failed(format!("{url} answered HTTP {}{none}", status.as_u16())));
            }
            let mut bytes = vec![];
            r.body_mut().as_reader().take(MOST + 1).read_to_end(&mut bytes).map_err(|e| Fail::io(format!("{url}: {e}"), &e))?;
            return if bytes.len() as u64 > MOST { Err(failed(format!("{url} is too large"))) } else { Ok(bytes) };
        }
        Err(failed(format!("{url} leads from one place to the next")))
    }
}

fn failed(message: String) -> Fail {
    Fail::new(crate::error::FailCode::Io, 2, message)
}

fn offline(url: &str, e: &ureq::Error) -> Fail {
    failed(format!("cannot reach {url}: {e}"))
}

fn archive_end() -> Result<String, Fail> {
    Ok(format!("{}.{}", platform()?, if cfg!(windows) { "zip" } else { "tar.gz" }))
}

/// The file of a line of `SHA256SUMS.txt`: `<sum>  <file>` or `<sum> *<file>`.
fn file_of(line: &str) -> Option<&str> {
    line.split_whitespace().nth(1).map(|f| f.trim_start_matches('*'))
}

fn from_tar_gz(archive: &[u8]) -> Option<Vec<u8>> {
    let mut tar = vec![];
    flate2::read::MultiGzDecoder::new(archive).take(MOST).read_to_end(&mut tar).ok()?;
    let mut rest = &tar[..];
    while let Some((head, after)) = rest.split_first_chunk::<512>() {
        let text = |r: std::ops::Range<usize>| std::str::from_utf8(&head[r]).ok().map(|s| s.trim_matches(['\0', ' ']));
        let size = text(124..136).and_then(|s| usize::from_str_radix(s, 8).ok())?;
        let is_file = matches!(head[156], b'0' | 0);
        if is_file && text(0..100).is_some_and(|n| n.trim_start_matches("./") == PROGRAM) {
            return after.get(..size).map(<[u8]>::to_vec);
        }
        rest = after.get(size.checked_next_multiple_of(512)?..)?;
    }
    None
}

fn from_zip(zip: &[u8]) -> Option<Vec<u8>> {
    let u16_at = |at: usize| Some(u16::from_le_bytes(*zip.get(at..)?.first_chunk()?) as usize);
    let u32_at = |at: usize| Some(u32::from_le_bytes(*zip.get(at..)?.first_chunk()?) as usize);
    let end = zip.windows(4).rposition(|w| w == b"PK\x05\x06")?;
    let mut at = u32_at(end + 16)?;
    for _ in 0..u16_at(end + 10)? {
        if zip.get(at..at.checked_add(4)?)? != b"PK\x01\x02" {
            return None;
        }
        let (method, packed, name, local) = (u16_at(at + 10)?, u32_at(at + 20)?, u16_at(at + 28)?, u32_at(at + 42)?);
        if zip.get(at + 46..at + 46 + name)? == PROGRAM.as_bytes() {
            let from = local + 30 + u16_at(local + 26)? + u16_at(local + 28)?;
            let data = zip.get(from..from.checked_add(packed)?)?;
            let mut out = vec![];
            return match method {
                0 => Some(data.to_vec()),
                8 => flate2::read::DeflateDecoder::new(data).take(MOST).read_to_end(&mut out).ok().map(|_| out),
                _ => None,
            };
        }
        at += 46 + name + u16_at(at + 30)? + u16_at(at + 32)?;
    }
    None
}

/// Put `program` in the place of `exe`, once it has said that it is `version`.
fn install(program: &[u8], exe: &Path, version: &str) -> Result<(), Fail> {
    let me = std::process::id();
    let new = exe.with_file_name(if cfg!(windows) { format!("ifcnext-new-{me}.exe") } else { format!(".ifcnext-new-{me}") });
    let done = write_program(&new, program).map_err(|e| cannot_write(&new, &e)).and_then(|()| {
        let says = Command::new(&new).arg("--version").output();
        let says = says.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_else(|e| e.to_string());
        if says != format!("ifcnext {version}") {
            return Err(failed(format!("the new program does not run here ({says:?}): nothing was changed")));
        }
        replace(&new, exe).map_err(|e| cannot_write(exe, &e))
    });
    if done.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    done
}

fn cannot_write(path: &Path, e: &std::io::Error) -> Fail {
    let hint = match e.kind() {
        std::io::ErrorKind::PermissionDenied if cfg!(windows) => " (use a terminal opened as administrator)",
        std::io::ErrorKind::PermissionDenied => " (use sudo)",
        _ => "",
    };
    Fail::io(format!("cannot write {}: {e}{hint}", path.display()), e)
}

fn write_program(path: &Path, program: &[u8]) -> std::io::Result<()> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o755);
    let mut f = o.open(path)?;
    std::io::Write::write_all(&mut f, program)?;
    f.sync_all()
}

#[cfg(not(windows))]
fn replace(new: &Path, exe: &Path) -> std::io::Result<()> {
    std::fs::rename(new, exe)
}

/// A program that runs can be renamed on Windows, not overwritten or deleted.
#[cfg(windows)]
fn replace(new: &Path, exe: &Path) -> std::io::Result<()> {
    const OLD: &str = "ifcnext-old-";
    let name = format!("{OLD}{}.exe", std::process::id());
    let (beside, temp) = (exe.with_file_name(&name), std::env::temp_dir());
    // what earlier upgrades could not delete, unless it still runs
    for folder in exe.parent().into_iter().chain([temp.as_path()]) {
        for f in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            if f.file_name().to_str().is_some_and(|n| n.starts_with(OLD) && n.ends_with(".exe")) {
                let _ = std::fs::remove_file(f.path());
            }
        }
    }
    std::fs::rename(exe, &beside)?;
    if let Err(e) = std::fs::rename(new, exe) {
        std::fs::rename(&beside, exe)?;
        return Err(e);
    }
    // out of the folder of the program, where it can (the same disk)
    let _ = std::fs::rename(&beside, temp.join(name));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_in_order() {
        let sorted = ["0.6.0-alpha", "0.6.0-alpha.1", "0.6.0-rc.2", "0.6.0-rc.10", "0.6.0", "0.6.1", "0.10.0", "1.0.0"];
        for (i, a) in sorted.iter().enumerate() {
            for (j, b) in sorted.iter().enumerate() {
                assert_eq!(compare(a, b), Some(i.cmp(&j)), "{a} {b}");
            }
        }
        for bad in ["", "1", "1.2", "1.2.3.4", "1.2.x", "+1.2.3", "1.2.3-", "1.2.3-a/../b", "../1.2.3", "latest"] {
            assert_eq!(compare(bad, "1.0.0"), None, "{bad}");
        }
    }

    #[test]
    fn others_look_after_some_programs() {
        for p in ["/home/a/.cargo/bin/ifcnext", r"C:\Users\a\.cargo\bin\ifcnext.exe", "/src/target/release/ifcnext", "/usr/bin/ifcnext"] {
            assert!(managed(Path::new(p)).is_some(), "{p}");
        }
        if !Path::new("/.dockerenv").exists() {
            assert!(managed(Path::new(r"C:\Users\a\AppData\Local\Programs\ifcnext\ifcnext.exe")).is_none());
            assert!(managed(Path::new("/home/a/.local/bin/ifcnext")).is_none());
        }
    }

    #[test]
    fn broken_archives_hold_no_program() {
        let tar = |name: &str, size: &str| {
            let mut t = vec![0u8; 512];
            t[..name.len()].copy_from_slice(name.as_bytes());
            t[124..124 + size.len()].copy_from_slice(size.as_bytes());
            t[156] = b'0';
            t.extend_from_slice(b"program");
            t.resize(1024, 0);
            let mut gz = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
            std::io::Write::write_all(&mut gz, &t).unwrap();
            gz.finish().unwrap()
        };
        assert_eq!(from_tar_gz(&tar(PROGRAM, "00000000007")).as_deref(), Some(&b"program"[..]));
        assert_eq!(from_tar_gz(&tar("other", "00000000007")), None);
        assert_eq!(from_tar_gz(&tar(PROGRAM, "77777777777")), None);
        assert_eq!(from_tar_gz(b"no"), None);
        for zip in [&b""[..], b"PK\x05\x06", &[b"PK\x05\x06", &[0xffu8; 18][..]].concat()] {
            assert_eq!(from_zip(zip), None);
        }
    }
}
