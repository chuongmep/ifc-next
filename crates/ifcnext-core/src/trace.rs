//! Helpers for the crate's log records (through the [`log`] facade: the
//! application chooses the logger). Records never carry file contents:
//! messages that may quote the file go through [`redact`].
//!
//! Levels: `error` a failed operation, `warn` something recovered or
//! skipped, `info` one line per model opened or index saved, `debug`
//! timings and decisions.

use std::borrow::Cow;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Time since a step started; nothing where there is no clock (the plain
/// browser module, where `Instant::now` panics).
pub(crate) struct Timer {
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    t: std::time::Instant,
}

impl Timer {
    pub(crate) fn start() -> Timer {
        Timer {
            #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
            t: std::time::Instant::now(),
        }
    }
}

impl std::fmt::Display for Timer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
        return write!(f, "{:.1} ms", self.t.elapsed().as_secs_f64() * 1e3);
        #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
        return f.write_str("? ms");
    }
}

/// `msg` with the text between backticks (the parser quotes the statement
/// it failed on: file contents) replaced by `...`.
pub(crate) fn redact(msg: &str) -> Cow<'_, str> {
    if !msg.contains('`') {
        return Cow::Borrowed(msg);
    }
    let mut out = String::with_capacity(msg.len());
    let mut quoted = false;
    for (i, part) in msg.split('`').enumerate() {
        if i > 0 {
            out.push('`');
        }
        out.push_str(if quoted { "..." } else { part });
        quoted = !quoted;
    }
    Cow::Owned(out)
}

/// Entities whose arguments failed to parse that are logged, at most: a
/// damaged file is read again and again (every query), and would fill the log.
const PARSE_FAILURES_LOGGED: usize = 20;
static PARSE_FAILURES: AtomicUsize = AtomicUsize::new(0);

/// Log (at `warn`) that the arguments of `#id` (a `ty` at byte `offset`) do
/// not parse; only the first [`PARSE_FAILURES_LOGGED`] of the process.
pub(crate) fn parse_failure(id: u64, ty: &str, offset: usize, err: &str) {
    if !log::log_enabled!(target: "ifcnext::step", log::Level::Warn) {
        return;
    }
    match PARSE_FAILURES.fetch_add(1, Ordering::Relaxed) {
        n if n < PARSE_FAILURES_LOGGED => log::warn!(target: "ifcnext::step", "#{id} {ty} (byte {offset}): arguments do not parse: {}", redact(err)),
        PARSE_FAILURES_LOGGED => log::warn!(target: "ifcnext::step", "more entities whose arguments do not parse: no longer logged"),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_contents_are_dropped() {
        assert_eq!(redact("no quotes"), "no quotes");
        assert_eq!(redact("syntax error at offset 3 in `('x',$)`"), "syntax error at offset 3 in `...`");
        assert_eq!(redact("a `b` c `d"), "a `...` c `...");
    }
}
