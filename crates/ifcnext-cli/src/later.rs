//! Tables for the next queries, made by another process: the answer is out and
//! this one ends, so whoever started it does not wait.

use ifcnext::cache;
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};

/// `ifcnext make-table FILE`.
pub fn make_table(file: &Path) -> ExitCode {
    ExitCode::from(!cache::make_table(file, true) as u8)
}

/// Start a process for each file whose table was left.
pub fn make_left_tables() {
    for file in cache::left_tables() {
        if let Err(e) = start(&file) {
            log::debug!(target: "ifcnext::query", "no table of {}: {e}", file.display());
        }
    }
}

fn start(file: &Path) -> std::io::Result<()> {
    let mut c = Command::new(std::env::current_exe()?);
    c.arg("make-table").arg(file).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // not in the caller's folder, which could not be removed meanwhile (Windows)
    c.current_dir(std::env::temp_dir());
    if let Some(cache) = cache::Cache::user() {
        c.env("IFCNEXT_CACHE_DIR", cache.dir());
    }
    detach(&mut c);
    c.spawn().map(drop)
}

/// Out of the caller's terminal, and behind what the user does.
#[cfg(windows)]
fn detach(c: &mut Command) {
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x8;
    const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x4000;
    const HANDLE_FLAG_INHERIT: u32 = 1;
    #[link(name = "kernel32")]
    extern "system" {
        fn SetHandleInformation(handle: *mut std::ffi::c_void, mask: u32, flags: u32) -> i32;
    }
    // a process gets every handle that can be inherited: with the caller's
    // pipes open in the new one, the caller would read on until it ends
    for handle in [std::io::stdin().as_raw_handle(), std::io::stdout().as_raw_handle(), std::io::stderr().as_raw_handle()] {
        // SAFETY: a handle of this process, or none (then it fails).
        unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) };
    }
    c.creation_flags(DETACHED_PROCESS | BELOW_NORMAL_PRIORITY_CLASS);
}

/// Not stopped with the caller's terminal.
#[cfg(unix)]
fn detach(c: &mut Command) {
    std::os::unix::process::CommandExt::process_group(c, 0);
}

#[cfg(not(any(windows, unix)))]
fn detach(_: &mut Command) {}
