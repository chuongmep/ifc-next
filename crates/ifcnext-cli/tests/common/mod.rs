//! Shared by the CLI's integration tests: start `ifcnext serve` on a port the OS picks.
#![allow(dead_code)] // not every test file uses all of it

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

/// The `--bind` for every test server: loopback, on a port the OS picks.
pub const LOCAL: &str = "127.0.0.1:0";

/// A running `ifcnext serve`, killed on drop.
pub struct Server {
    pub child: Child,
    pub addr: String,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Spawn `cmd`, an `ifcnext serve` bound to [`LOCAL`], and wait for its
/// start-up line, which names the address it listens on.
///
/// The server asks the OS for its port itself, so no other test can take the
/// port between picking it and binding it, and the test never mistakes a
/// half-started server (or a TCP self-connect) for a ready one. Panics with
/// what the server printed when it exits first or takes longer than 20 s.
pub fn launch(cmd: &mut Command) -> Server {
    let mut child = cmd.stderr(Stdio::piped()).spawn().unwrap();
    let stderr = child.stderr.take().unwrap();
    let (tx, rx) = mpsc::channel();
    // keeps reading after the start-up line, so the server never blocks on a full pipe
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines() {
            let Ok(line) = line else { break };
            let _ = tx.send(line);
        }
    });
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut seen = String::new();
    loop {
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(line) => {
                if let Some(addr) = line.split_once(" on http://").and_then(|(_, rest)| rest.split_whitespace().next()) {
                    return Server { child, addr: addr.to_string() };
                }
                seen.push_str(&line);
                seen.push('\n');
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let why = if e == RecvTimeoutError::Timeout { "did not start within 20 s" } else { "exited before listening" };
                panic!("server {why}; it printed:\n{seen}");
            }
        }
    }
}

/// The program, with a cache of its own: tests leave the user's alone.
pub fn ifcnext() -> std::process::Command {
    static DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    let dir = DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("ifcnext-test-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    });
    let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_ifcnext"));
    c.env("IFCNEXT_CACHE_DIR", dir);
    c
}
