//! Time where the plain browser module (`wasm32-unknown-unknown`) has none:
//! `Instant::now` and `SystemTime::now` panic there, so durations are 0 and
//! "now" is what the host last gave [`set_clock`].

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
static CLOCK_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Give the time (milliseconds since 1970-01-01 UTC) on a target with no clock
/// of its own (the browser module); elsewhere it does nothing.
pub fn set_clock(unix_ms: u64) {
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    CLOCK_MS.store(unix_ms, std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    let _ = unix_ms;
}

/// Seconds since 1970-01-01 UTC (0 when unknown).
pub(crate) fn unix_secs() -> i64 {
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    return (CLOCK_MS.load(std::sync::atomic::Ordering::Relaxed) / 1000) as i64;
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    return std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
}

/// Seconds since a step started; 0 where there is no clock.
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

    pub(crate) fn seconds(&self) -> f64 {
        #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
        return self.t.elapsed().as_secs_f64();
        #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
        return 0.0;
    }
}
