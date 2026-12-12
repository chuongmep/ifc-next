//! The logger every front end shares (the C ABI, the browser module, the
//! command line): a ring buffer of the last [`CAPACITY`] records, always on,
//! plus optional output to stderr and to a file.
//!
//! The crates log through the [`log`] facade. [`init`] installs this logger
//! once (idempotent) and reads the environment:
//!
//! - `IFCNEXT_LOG=off|error|warn|info|debug|trace`: the level, and output to
//!   stderr (unless `IFCNEXT_LOG_FILE` is set too);
//! - `IFCNEXT_LOG_FILE=<path>`: output appended to that file (opened on the
//!   first record), at `info` unless `IFCNEXT_LOG` says otherwise.
//!
//! Without either the library prints nothing: the ring buffer keeps the
//! warnings and errors (and more when the level asks for more), which the
//! `diagnostics` operation reports. The `log` operation changes the level and
//! the outputs at run time.
//!
//! When the host application installed a logger of its own first (a Rust
//! program with `env_logger`, `tracing-log`, ...), it is kept: everything
//! goes to it, and the ring buffer then only holds what this crate records
//! itself (operation errors, panics, operation start and end), not the
//! records of the `ifcnext` crates.
//!
//! What is never logged: entity attributes or other file contents (messages
//! go through [`redact`]), credentials, tokens, request headers, and the
//! query strings of URLs (presigned and SAS URLs carry their signature
//! there). Paths are logged.

use crate::{panic_message, ErrorCode, OpError, OpResult, Records};
use log::{Level, LevelFilter, Log, Metadata, Record};
use serde_json::{json, Value as Json};
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io::Write;

#[cfg(not(target_arch = "wasm32"))]
use std::fs::File;
/// WebAssembly has no log file: nothing of `std::fs` may be linked in (the
/// browser modules import nothing for it).
#[cfg(target_arch = "wasm32")]
enum File {}
#[cfg(target_arch = "wasm32")]
impl Write for File {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        match *self {}
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match *self {}
    }
}
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, Once};

/// Records the ring buffer keeps.
pub const CAPACITY: usize = 500;

/// Target of the records about operations (start, end, errors, panics).
pub const TARGET: &str = "ifcnext::op";

/// One log record.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// Sequence number: 1 for the first record of the process, then +1.
    pub seq: u64,
    /// Milliseconds since 1970-01-01 UTC (None: no clock).
    pub time_ms: Option<u64>,
    pub level: Level,
    /// The module that logged it (`ifcnext::model`, `ifcnext::op`, ...).
    pub target: String,
    /// The operation running on the thread that logged it.
    pub op: Option<String>,
    pub message: String,
}

impl Entry {
    /// `{"seq","time","level","target","op"?,"message"}`.
    pub fn to_json(&self) -> Json {
        let mut v = json!({
            "seq": self.seq,
            "time": self.time_ms.map(utc),
            "level": level_name(self.level),
            "target": self.target,
            "message": self.message,
        });
        if let Some(op) = &self.op {
            v["op"] = json!(op);
        }
        v
    }

    /// One line of text: `2026-12-11T09:30:00.123Z WARN  ifcnext::model [open] message`.
    pub fn line(&self) -> String {
        let time = self.time_ms.map(utc).unwrap_or_else(|| "-".into());
        let op = self.op.as_deref().map(|o| format!(" [{o}]")).unwrap_or_default();
        format!("{time} {:<5} {}{op} {}", self.level, self.target, self.message)
    }
}

/// `error`, `warn`, `info`, `debug`, `trace`.
pub fn level_name(l: Level) -> &'static str {
    match l {
        Level::Error => "error",
        Level::Warn => "warn",
        Level::Info => "info",
        Level::Debug => "debug",
        Level::Trace => "trace",
    }
}

/// `off`, `error`, `warn`, `info`, `debug`, `trace`.
pub fn filter_name(l: LevelFilter) -> &'static str {
    l.to_level().map_or("off", level_name)
}

/// A level name (case-insensitive): `off`, `error`, `warn`, `info`, `debug` or `trace`.
pub fn parse_level(s: &str) -> Option<LevelFilter> {
    s.trim().parse().ok()
}

/// The last `cap` records, numbered.
#[derive(Debug)]
pub struct Ring {
    cap: usize,
    buf: VecDeque<Entry>,
    last: u64,
}

impl Ring {
    pub const fn new(cap: usize) -> Ring {
        Ring { cap, buf: VecDeque::new(), last: 0 }
    }
    /// Add `e` with the next sequence number (the oldest record goes when full).
    pub fn push(&mut self, mut e: Entry) -> &Entry {
        self.last += 1;
        e.seq = self.last;
        if self.buf.len() >= self.cap {
            self.buf.pop_front();
        }
        self.buf.push_back(e);
        self.buf.back().expect("just pushed")
    }
    /// The last `n` records, oldest first.
    pub fn recent(&self, n: usize) -> Vec<Entry> {
        self.buf.iter().skip(self.buf.len().saturating_sub(n)).cloned().collect()
    }
    /// The records after sequence number `seq`, oldest first.
    pub fn since(&self, seq: u64) -> Vec<Entry> {
        self.buf.iter().filter(|e| e.seq > seq).cloned().collect()
    }
    /// The sequence number of the last record (0: none yet).
    pub fn last_seq(&self) -> u64 {
        self.last
    }
    pub fn len(&self) -> usize {
        self.buf.len()
    }
    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }
}

/// Where the records go, besides the ring buffer.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// The least severe level recorded (the ring buffer keeps warnings and
    /// errors even when this is `off` or `error`).
    pub level: LevelFilter,
    /// Print records of `level` and above on stderr.
    pub stderr: bool,
    /// Append records of `level` and above to this file.
    pub file: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Config {
        Config { level: LevelFilter::Warn, stderr: false, file: None }
    }
}

impl Config {
    /// The configuration the environment asks for (see the module docs), and
    /// what was wrong with it.
    pub fn from_env() -> (Config, Option<String>) {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
        let file = var("IFCNEXT_LOG_FILE").map(PathBuf::from);
        let mut problem = None;
        let level = var("IFCNEXT_LOG").and_then(|v| {
            let l = parse_level(&v);
            if l.is_none() {
                problem = Some(format!("IFCNEXT_LOG={v:?} is not a level (off, error, warn, info, debug, trace); ignored"));
            }
            l
        });
        let c = Config {
            level: level.unwrap_or(if file.is_some() { LevelFilter::Info } else { LevelFilter::Warn }),
            stderr: level.is_some_and(|l| l != LevelFilter::Off) && file.is_none(),
            file,
        };
        (c, problem)
    }
}

struct State {
    config: Config,
    /// The open log file (opened on the first record written to it).
    out: Option<File>,
    /// Opening or writing the file failed: no more tries until it is set again.
    file_broken: bool,
    ring: Ring,
    last_error: Option<Entry>,
}

static STATE: Mutex<State> = Mutex::new(State {
    config: Config { level: LevelFilter::Warn, stderr: false, file: None },
    out: None,
    file_broken: false,
    ring: Ring::new(CAPACITY),
    last_error: None,
});

/// `Config::level` and the capture level, as `LevelFilter as usize`, for the
/// lock-free checks.
static LEVEL: AtomicUsize = AtomicUsize::new(LevelFilter::Warn as usize);
static CAPTURE: AtomicUsize = AtomicUsize::new(LevelFilter::Warn as usize);
/// This logger is the one installed in the `log` facade.
static OURS: AtomicBool = AtomicBool::new(false);
static INIT: Once = Once::new();
/// The front end, for the diagnostics report.
static HOST: Mutex<&'static str> = Mutex::new("library");
/// Milliseconds since the epoch, given by the host where the module has no clock.
static CLOCK_MS: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static OP: RefCell<Option<String>> = const { RefCell::new(None) };
    static PANIC_LOGGED: Cell<bool> = const { Cell::new(false) };
}

fn lock() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|p| p.into_inner())
}

fn filter_of(n: usize) -> LevelFilter {
    [LevelFilter::Off, LevelFilter::Error, LevelFilter::Warn, LevelFilter::Info, LevelFilter::Debug, LevelFilter::Trace].get(n).copied().unwrap_or(LevelFilter::Trace)
}

/// The least severe level the ring buffer keeps: warnings at least, more
/// when the configured or the capture level asks for it.
fn ring_level() -> LevelFilter {
    LevelFilter::Warn.max(filter_of(LEVEL.load(Ordering::Relaxed))).max(filter_of(CAPTURE.load(Ordering::Relaxed)))
}

fn update_max_level() {
    if OURS.load(Ordering::Acquire) {
        log::set_max_level(ring_level());
    }
}

/// Whether the records of `target` at `level` are kept. Other crates (the
/// HTTP client, TLS) only get their warnings and errors in: their debug
/// output names URLs whole.
fn wanted(level: Level, target: &str) -> bool {
    level <= ring_level() && (level <= Level::Warn || target.starts_with("ifcnext"))
}

struct Logger;
static LOGGER: Logger = Logger;

impl Log for Logger {
    fn enabled(&self, m: &Metadata) -> bool {
        wanted(m.level(), m.target())
    }
    fn log(&self, r: &Record) {
        if self.enabled(r.metadata()) {
            store(r.level(), r.target(), r.args().to_string());
        }
    }
    fn flush(&self) {
        if let Some(f) = lock().out.as_mut() {
            let _ = f.flush();
        }
    }
}

/// Install the logger (once; later calls do nothing) with the configuration
/// of the environment (see the module docs).
pub fn init() {
    INIT.call_once(|| {
        let ours = log::set_logger(&LOGGER).is_ok();
        OURS.store(ours, Ordering::Release);
        let (c, problem) = Config::from_env();
        apply(c, false).expect("a file is not opened here");
        if let Some(p) = problem {
            record(Level::Warn, "ifcnext::log", format_args!("{p}"));
        }
    });
}

/// Whether this logger is the one the `log` facade uses (false: the host
/// application installed its own first).
pub fn installed() -> bool {
    OURS.load(Ordering::Acquire)
}

/// Name the front end (`c-abi`, `wasm`, `cli`) in the diagnostics report.
pub fn set_host(name: &'static str) {
    *HOST.lock().unwrap_or_else(|p| p.into_inner()) = name;
}

pub fn host() -> &'static str {
    *HOST.lock().unwrap_or_else(|p| p.into_inner())
}

/// The current configuration.
pub fn config() -> Config {
    lock().config.clone()
}

/// Change the configuration. A new file is opened (appended to) now, so a
/// path that cannot be written to is an error here and the configuration
/// stays as it was.
pub fn configure(c: Config) -> std::io::Result<()> {
    init();
    apply(c, true)
}

fn apply(c: Config, open_now: bool) -> std::io::Result<()> {
    let mut s = lock();
    if c.file != s.config.file {
        s.out = match &c.file {
            Some(p) if open_now => Some(open_log(p)?),
            _ => None,
        };
        s.file_broken = false;
    }
    LEVEL.store(c.level as usize, Ordering::Relaxed);
    s.config = c;
    drop(s);
    update_max_level();
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn open_log(p: &Path) -> std::io::Result<File> {
    std::fs::OpenOptions::new().create(true).append(true).open(p)
}

#[cfg(target_arch = "wasm32")]
fn open_log(_: &Path) -> std::io::Result<File> {
    Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "no log file in WebAssembly"))
}

/// Keep records of `level` and above in the ring buffer whatever the
/// configured level (`ifcnext doctor` captures debug records while it opens
/// a model); the previous capture level is returned, to restore.
pub fn set_capture(level: LevelFilter) -> LevelFilter {
    let prev = filter_of(CAPTURE.swap(level as usize, Ordering::Relaxed));
    update_max_level();
    prev
}

/// Give the time (milliseconds since 1970-01-01 UTC) where the module has no
/// clock of its own (the browser module): records are stamped with it.
pub fn set_clock(unix_ms: u64) {
    CLOCK_MS.store(unix_ms, Ordering::Relaxed);
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
fn now_ms() -> Option<u64> {
    Some(CLOCK_MS.load(Ordering::Relaxed)).filter(|&t| t > 0)
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
fn now_ms() -> Option<u64> {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_millis() as u64)
}

/// The operation running on this thread.
pub fn current_op() -> Option<String> {
    OP.try_with(|o| o.borrow().clone()).ok().flatten()
}

/// Names the operation running on this thread (records logged meanwhile
/// carry it) until dropped.
pub struct OpScope {
    prev: Option<String>,
}

impl OpScope {
    pub fn enter(op: &str) -> OpScope {
        let prev = OP.try_with(|o| o.replace(Some(op.to_string()))).ok().flatten();
        OpScope { prev }
    }
}

impl Drop for OpScope {
    fn drop(&mut self) {
        let prev = self.prev.take();
        let _ = OP.try_with(|o| *o.borrow_mut() = prev);
    }
}

/// Keep a record (ring buffer, then stderr and the file per the configuration).
fn store(level: Level, target: &str, message: String) {
    let e = Entry { seq: 0, time_ms: now_ms(), level, target: target.to_string(), op: current_op(), message: redact(&message).into_owned() };
    let mut s = lock();
    let e = s.ring.push(e).clone();
    if level == Level::Error {
        s.last_error = Some(e.clone());
    }
    if level <= s.config.level && (s.config.stderr || s.config.file.is_some()) {
        let line = e.line();
        if s.config.stderr {
            let _ = writeln!(std::io::stderr().lock(), "{line}");
        }
        write_file(&mut s, &line);
    }
}

fn write_file(s: &mut State, line: &str) {
    let Some(path) = s.config.file.clone() else { return };
    if s.file_broken {
        return;
    }
    if s.out.is_none() {
        match open_log(&path) {
            Ok(f) => s.out = Some(f),
            Err(e) => return file_failed(s, &path, &e),
        }
    }
    if let Err(e) = s.out.as_mut().map_or(Ok(()), |f| writeln!(f, "{line}")) {
        file_failed(s, &path, &e);
    }
}

/// The file cannot be written: say so in the ring buffer (and on stderr when
/// that is on), and stop trying until it is set again.
fn file_failed(s: &mut State, path: &Path, e: &std::io::Error) {
    s.file_broken = true;
    s.out = None;
    let e = Entry { seq: 0, time_ms: now_ms(), level: Level::Warn, target: "ifcnext::log".into(), op: None, message: format!("cannot write the log file {}: {e}", path.display()) };
    let e = s.ring.push(e).clone();
    if s.config.stderr {
        let _ = writeln!(std::io::stderr().lock(), "{}", e.line());
    }
}

/// Log a record of this crate: through the `log` facade when the host
/// application installed its own logger, and into the ring buffer always.
pub fn record(level: Level, target: &str, args: std::fmt::Arguments) {
    if !installed() && level <= log::max_level() {
        log::logger().log(&Record::builder().level(level).target(target).args(args).build());
    }
    if wanted(level, target) {
        store(level, target, args.to_string());
    }
}

/// The last `n` records, oldest first.
pub fn recent(n: usize) -> Vec<Entry> {
    lock().ring.recent(n)
}

/// The records after sequence number `seq`, oldest first.
pub fn since(seq: u64) -> Vec<Entry> {
    lock().ring.since(seq)
}

/// The sequence number of the last record (0: none yet).
pub fn last_seq() -> u64 {
    lock().ring.last_seq()
}

/// The last record of level `error`.
pub fn last_error() -> Option<Entry> {
    lock().last_error.clone()
}

/// Milliseconds since an operation started (none where there is no clock: the plain browser module).
pub struct Timer {
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    t: std::time::Instant,
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    t: Option<u64>,
}

impl Timer {
    pub fn start() -> Timer {
        #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
        return Timer { t: std::time::Instant::now() };
        #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
        return Timer { t: now_ms() };
    }
    pub fn ms(&self) -> Option<f64> {
        #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
        return Some(self.t.elapsed().as_secs_f64() * 1e3);
        #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
        return self.t.zip(now_ms()).map(|(a, b)| b.saturating_sub(a) as f64);
    }
}

impl std::fmt::Display for Timer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.ms() {
            Some(ms) => write!(f, "{ms:.1} ms"),
            None => f.write_str("? ms"),
        }
    }
}

/// The level an operation error is logged at: `error` for what failed on
/// this side (I/O, an IFC file that cannot be read, a panic, a bug),
/// `warn` for a request that cannot be honoured (bad arguments, not found,
/// not allowed, too large, ...).
pub fn error_level(code: ErrorCode) -> Level {
    match code {
        ErrorCode::Io | ErrorCode::Ifc | ErrorCode::Panic | ErrorCode::Internal => Level::Error,
        _ => Level::Warn,
    }
}

/// Log that operation `op` failed with `e`.
pub fn op_failed(op: &str, e: &OpError) {
    record(error_level(e.code), TARGET, format_args!("{op} failed: {}: {}", e.code, e.message));
}

/// Log that a panic was caught (by a front end's guard) with payload message `msg`.
pub fn panicked(what: &str, msg: &str) {
    record(Level::Error, TARGET, format_args!("{what} panicked: {msg}"));
}

/// Whether the last panic on this thread was already logged by [`traced`]
/// (and forget it): a front end that catches it logs it only when not.
pub fn take_panic_logged() -> bool {
    PANIC_LOGGED.try_with(|c| c.replace(false)).unwrap_or(false)
}

/// Run operation `op` for a front end: the records logged meanwhile on this
/// thread carry its name; its start and end (with the time taken) are logged
/// at `debug`, an error at `warn` or `error` (see [`error_level`]) and a
/// panic at `error` (the panic then goes on to the caller).
pub fn traced<T>(op: &str, f: impl FnOnce() -> OpResult<T>) -> OpResult<T> {
    init();
    let _scope = OpScope::enter(op);
    let t = Timer::start();
    // following the log must not add to it at every look
    let quiet = QUIET_OPS.contains(&op);
    if !quiet {
        record(Level::Debug, TARGET, format_args!("{op} started"));
    }
    let r = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(r) => r,
        Err(p) => {
            panicked(op, &panic_message(p.as_ref()));
            let _ = PANIC_LOGGED.try_with(|c| c.set(true));
            std::panic::resume_unwind(p)
        }
    };
    match &r {
        Ok(_) if quiet => {}
        Ok(_) => record(Level::Debug, TARGET, format_args!("{op} finished in {t}")),
        Err(e) => op_failed(op, e),
    }
    r
}

/// Operations whose start and end [`traced`] does not log: those that read the log.
const QUIET_OPS: &[&str] = &["log", "diagnostics"];

/// The records of a streaming operation, with the operation named while
/// each is made, an error record logged as [`traced`] logs errors, and the
/// end logged at `debug` with the number of records and the time taken.
pub fn traced_records(op: &str, records: Records) -> Records {
    Box::new(TracedRecords { op: op.to_string(), inner: records, n: 0, t: Timer::start(), done: false })
}

struct TracedRecords {
    op: String,
    inner: Records,
    n: u64,
    t: Timer,
    done: bool,
}

impl Iterator for TracedRecords {
    type Item = OpResult<crate::Out>;
    fn next(&mut self) -> Option<Self::Item> {
        let _scope = OpScope::enter(&self.op);
        let r = self.inner.next();
        match &r {
            Some(Ok(_)) => self.n += 1,
            Some(Err(e)) => op_failed(&self.op, e),
            None if !self.done => {
                self.done = true;
                record(Level::Debug, TARGET, format_args!("{} streamed {} records in {}", self.op, self.n, self.t));
            }
            None => {}
        }
        r
    }
}

/// `msg` without anything that may be file contents or a secret: text
/// between backticks (the parser quotes the statement it failed on) becomes
/// `` `...` ``, and the query string of a URL (a presigned or SAS signature)
/// becomes `?...`.
pub fn redact(msg: &str) -> Cow<'_, str> {
    if !msg.contains('`') && !msg.contains("://") {
        return Cow::Borrowed(msg);
    }
    let mut out = String::with_capacity(msg.len());
    let mut rest = msg;
    // quoted contents
    while let Some(a) = rest.find('`') {
        out.push_str(&rest[..a]);
        match rest[a + 1..].find('`') {
            Some(b) => {
                out.push_str("`...`");
                rest = &rest[a + 1 + b + 1..];
            }
            None => {
                out.push_str("`...");
                rest = "";
            }
        }
    }
    out.push_str(rest);
    // URL query strings
    let mut res = String::with_capacity(out.len());
    let mut s = out.as_str();
    while let Some(i) = s.find("://") {
        // the URL runs to the next white space or quote
        let end = s[i..].find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ')')).map_or(s.len(), |e| i + e);
        let url = &s[..end];
        match url[i..].find('?') {
            Some(q) => {
                res.push_str(&url[..i + q]);
                res.push_str("?...");
            }
            None => res.push_str(url),
        }
        s = &s[end..];
    }
    res.push_str(s);
    Cow::Owned(res)
}

/// `2026-12-11T09:30:00.123Z` from milliseconds since 1970-01-01 UTC.
pub fn utc(ms: u64) -> String {
    let secs = ms / 1000;
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // civil date from days since 1970-01-01 (H. Hinnant's algorithm)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z", rem / 3600, rem / 60 % 60, rem % 60, ms % 1000)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Tests that change the global configuration run one at a time.
    pub(crate) static SERIAL: Mutex<()> = Mutex::new(());

    pub(crate) fn serial() -> MutexGuard<'static, ()> {
        SERIAL.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The records after `seq` of target `ifcnext::test` or of an operation
    /// named `unit.*`: tests running meanwhile log too.
    fn mine(seq: u64) -> Vec<Entry> {
        since(seq).into_iter().filter(|e| e.target == "ifcnext::test" || e.op.as_deref().is_some_and(|o| o.starts_with("unit."))).collect()
    }

    fn entry(message: &str) -> Entry {
        Entry { seq: 0, time_ms: Some(0), level: Level::Warn, target: "t".into(), op: None, message: message.into() }
    }

    #[test]
    fn ring_keeps_the_last_records_in_order() {
        let mut r = Ring::new(3);
        assert!(r.is_empty() && r.last_seq() == 0);
        for i in 0..5 {
            r.push(entry(&i.to_string()));
        }
        assert_eq!(r.len(), 3);
        assert_eq!(r.last_seq(), 5);
        let all: Vec<_> = r.recent(10).into_iter().map(|e| (e.seq, e.message)).collect();
        assert_eq!(all, [(3, "2".to_string()), (4, "3".into()), (5, "4".into())]);
        assert_eq!(r.recent(1)[0].message, "4");
        assert_eq!(r.since(4).len(), 1);
        assert_eq!(r.since(0).len(), 3);
        assert!(r.since(5).is_empty());
    }

    #[test]
    fn times_are_utc() {
        assert_eq!(utc(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(utc(1_369_353_600_000), "2013-05-24T00:00:00.000Z");
        assert_eq!(utc(951_782_400_123), "2000-02-29T00:00:00.123Z");
        assert_eq!(utc(1_797_033_599_999), "2026-12-11T23:59:59.999Z");
    }

    #[test]
    fn redaction() {
        assert_eq!(redact("plain text"), "plain text");
        assert_eq!(redact("#5: syntax error at offset 3 in `('secret',$)`"), "#5: syntax error at offset 3 in `...`");
        assert_eq!(redact("a `b` c `d"), "a `...` c `...");
        assert_eq!(redact("GET https://acct.blob.core.windows.net/c/m.ifc?sv=1&sig=SECRET failed"), "GET https://acct.blob.core.windows.net/c/m.ifc?... failed");
        assert_eq!(redact("\"s3://b/k.ifc?X-Amz-Signature=abc\" and https://h/p"), "\"s3://b/k.ifc?...\" and https://h/p");
        assert_eq!(redact("C:/data/model.ifc: not found"), "C:/data/model.ifc: not found");
    }

    #[test]
    fn levels_parse_and_print() {
        assert_eq!(parse_level("DEBUG"), Some(LevelFilter::Debug));
        assert_eq!(parse_level(" off "), Some(LevelFilter::Off));
        assert_eq!(parse_level("loud"), None);
        assert_eq!(filter_name(LevelFilter::Off), "off");
        assert_eq!(filter_name(LevelFilter::Trace), "trace");
        assert_eq!(error_level(ErrorCode::Ifc), Level::Error);
        assert_eq!(error_level(ErrorCode::NotFound), Level::Warn);
    }

    #[test]
    fn levels_decide_what_is_kept() {
        let _s = serial();
        init();
        let before = config();
        configure(Config::default()).unwrap();
        let seq = last_seq();
        record(Level::Info, "ifcnext::test", format_args!("not kept"));
        record(Level::Warn, "ifcnext::test", format_args!("kept"));
        let got: Vec<_> = mine(seq).into_iter().map(|e| e.message).collect();
        assert_eq!(got, ["kept"]);
        // more when the level asks for it (dependencies' records only from warn up)
        configure(Config { level: LevelFilter::Debug, ..Config::default() }).unwrap();
        let seq = last_seq();
        record(Level::Debug, "ifcnext::test", format_args!("debug kept"));
        record(Level::Debug, "ureq::unit", format_args!("GET https://h/x?sig=1"));
        record(Level::Trace, "ifcnext::test", format_args!("trace dropped"));
        let got: Vec<_> = mine(seq).into_iter().map(|e| e.message).collect();
        assert_eq!(got, ["debug kept"]);
        // off: nothing is printed, warnings are still kept
        configure(Config { level: LevelFilter::Off, ..Config::default() }).unwrap();
        let seq = last_seq();
        record(Level::Warn, "ifcnext::test", format_args!("still kept"));
        assert_eq!(mine(seq).len(), 1);
        // a capture level keeps more without changing the configuration
        let prev = set_capture(LevelFilter::Debug);
        record(Level::Debug, "ifcnext::test", format_args!("captured"));
        set_capture(prev);
        record(Level::Debug, "ifcnext::test", format_args!("not captured"));
        let got: Vec<_> = mine(seq).into_iter().map(|e| e.message).collect();
        assert_eq!(got, ["still kept", "captured"]);
        // errors are remembered, with the operation that logged them
        {
            let _op = OpScope::enter("unit.x");
            record(Level::Error, "ifcnext::test", format_args!("it broke"));
        }
        let e = mine(seq).pop().unwrap();
        assert_eq!((e.level, e.op.as_deref(), e.message.as_str()), (Level::Error, Some("unit.x"), "it broke"));
        assert!(last_error().is_some_and(|l| l.seq >= e.seq));
        assert_eq!(current_op(), None);
        configure(before).unwrap();
    }

    #[test]
    fn file_output() {
        let _s = serial();
        init();
        let before = config();
        let p = std::env::temp_dir().join(format!("ifcnext-log-{}.log", std::process::id()));
        let _ = std::fs::remove_file(&p);
        configure(Config { level: LevelFilter::Info, stderr: false, file: Some(p.clone()) }).unwrap();
        record(Level::Info, "ifcnext::test", format_args!("to the file"));
        record(Level::Debug, "ifcnext::test", format_args!("below the level"));
        {
            let _op = OpScope::enter("open");
            record(Level::Warn, "ifcnext::test", format_args!("token https://h/m.ifc?sig=SECRET"));
        }
        configure(before.clone()).unwrap();
        record(Level::Warn, "ifcnext::test", format_args!("after the file was closed"));
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains(" INFO  ifcnext::test to the file\n"), "{text}");
        assert!(text.contains(" WARN  ifcnext::test [open] token https://h/m.ifc?...\n"), "{text}");
        assert!(!text.contains("below the level") && !text.contains("SECRET") && !text.contains("after the file"), "{text}");
        // only this test's lines: other tests of the crate run in parallel and log to the same file
        let mine = |t: &str| t.lines().filter(|l| l.contains(" ifcnext::test ")).count();
        assert_eq!(mine(&text), 2, "{text}");
        // appended, not replaced
        configure(Config { level: LevelFilter::Info, stderr: false, file: Some(p.clone()) }).unwrap();
        record(Level::Info, "ifcnext::test", format_args!("again"));
        configure(before.clone()).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert_eq!(mine(&text), 3, "{text}");
        // a file that cannot be opened is an error, and changes nothing
        let bad = std::env::temp_dir().join("ifcnext-no-such-dir").join("x").join("y.log");
        assert!(configure(Config { level: LevelFilter::Debug, stderr: false, file: Some(bad) }).is_err());
        assert_eq!(config(), before);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn environment() {
        let _s = serial();
        // read, not applied: the test process keeps its configuration
        let saved: Vec<_> = ["IFCNEXT_LOG", "IFCNEXT_LOG_FILE"].iter().map(|k| (k, std::env::var_os(k))).collect();
        let set = |log: Option<&str>, file: Option<&str>| {
            for (k, v) in [("IFCNEXT_LOG", log), ("IFCNEXT_LOG_FILE", file)] {
                match v {
                    Some(v) => std::env::set_var(k, v),
                    None => std::env::remove_var(k),
                }
            }
            Config::from_env()
        };
        assert_eq!(set(None, None), (Config::default(), None));
        assert_eq!(set(Some("debug"), None).0, Config { level: LevelFilter::Debug, stderr: true, file: None });
        assert_eq!(set(Some("off"), None).0, Config { level: LevelFilter::Off, stderr: false, file: None });
        assert_eq!(set(None, Some("a.log")).0, Config { level: LevelFilter::Info, stderr: false, file: Some("a.log".into()) });
        assert_eq!(set(Some("trace"), Some("a.log")).0, Config { level: LevelFilter::Trace, stderr: false, file: Some("a.log".into()) });
        let (c, problem) = set(Some("loud"), None);
        assert_eq!(c, Config::default());
        assert!(problem.unwrap().contains("IFCNEXT_LOG=\"loud\""));
        for (k, v) in saved {
            match v {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }
    }

    #[test]
    fn traced_operations() {
        let _s = serial();
        init();
        let before = config();
        configure(Config { level: LevelFilter::Debug, ..Config::default() }).unwrap();
        let seq = last_seq();
        assert_eq!(traced("unit.ok", || Ok(5)).unwrap(), 5);
        let e = traced::<()>("unit.bad", || Err(OpError::new(ErrorCode::BadRequest, "no `secret` here"))).unwrap_err();
        assert_eq!(e.message, "no `secret` here"); // the caller gets the error as it was
        let got: Vec<_> = mine(seq).into_iter().map(|e| (level_name(e.level), e.op.unwrap_or_default(), e.message)).collect();
        assert_eq!(got[0], ("debug", "unit.ok".into(), "unit.ok started".into()));
        assert!(got[1].2.starts_with("unit.ok finished in "), "{got:?}");
        assert_eq!(got[3], ("warn", "unit.bad".into(), "unit.bad failed: bad_request: no `...` here".into()));
        // a panic is logged, then goes on
        let seq = last_seq();
        let p = std::panic::catch_unwind(|| traced::<()>("unit.panic", || panic!("boom")));
        assert!(p.is_err());
        assert!(take_panic_logged() && !take_panic_logged());
        let got: Vec<_> = mine(seq).into_iter().map(|e| e.message).collect();
        assert!(got.contains(&"unit.panic panicked: boom".to_string()), "{got:?}");
        // records
        let seq = last_seq();
        let recs: Records = Box::new(vec![Ok(crate::Out::default()), Err(OpError::new(ErrorCode::Ifc, "bad"))].into_iter());
        assert_eq!(traced_records("unit.stream", recs).count(), 2);
        let got: Vec<_> = mine(seq).into_iter().map(|e| e.message).collect();
        assert_eq!(got[0], "unit.stream failed: ifc: bad");
        assert!(got[1].starts_with("unit.stream streamed 1 records in "), "{got:?}");
        configure(before).unwrap();
    }
}
