//! Limits: requests a minute, requests working on models, and body bytes held.

use super::reply::{header, set_extra};
use super::Config;
use ifcnext_ops::{ErrorCode, OpError};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};

/// Requests counted per caller (a token bucket each): `limit` a minute, as
/// many at once (a burst) after a quiet minute.
#[derive(Default)]
pub(super) struct Limiter {
    buckets: Mutex<std::collections::HashMap<String, (f64, std::time::Instant)>>,
}

/// Callers counted at once; past it the full buckets (quiet callers) are dropped.
const MAX_BUCKETS: usize = 10_000;

impl Limiter {
    /// Count one request of `who`: `Ok(remaining)`, or `Err(seconds to wait)`.
    fn take(&self, who: &str, limit: u32) -> Result<u32, u64> {
        let now = std::time::Instant::now();
        let per_sec = f64::from(limit) / 60.0;
        let full = f64::from(limit);
        let mut b = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
        if b.len() >= MAX_BUCKETS && !b.contains_key(who) {
            b.retain(|_, (tokens, at)| *tokens + now.duration_since(*at).as_secs_f64() * per_sec < full);
        }
        let (tokens, at) = b.entry(who.to_string()).or_insert((full, now));
        *tokens = (*tokens + now.duration_since(*at).as_secs_f64() * per_sec).min(full);
        *at = now;
        if *tokens >= 1.0 {
            *tokens -= 1.0;
            Ok(*tokens as u32)
        } else {
            Err(((1.0 - *tokens) / per_sec).ceil().max(1.0) as u64)
        }
    }
}

/// Count the request against `bucket`'s `limit` a minute; the `RateLimit-*`
/// headers of the reply; `rate_limited` over it.
pub(super) fn count(limiter: &Limiter, bucket: &str, limit: u32) -> Result<(), OpError> {
    if limit == 0 {
        return Ok(());
    }
    let reset = |remaining: u32| (u64::from(limit - remaining.min(limit)) * 60).div_ceil(u64::from(limit));
    match limiter.take(bucket, limit) {
        Ok(remaining) => {
            set_extra(vec![header("RateLimit-Limit", &limit.to_string()), header("RateLimit-Remaining", &remaining.to_string()), header("RateLimit-Reset", &reset(remaining).to_string())]);
            Ok(())
        }
        Err(wait) => {
            set_extra(vec![header("RateLimit-Limit", &limit.to_string()), header("RateLimit-Remaining", "0"), header("RateLimit-Reset", &wait.to_string()), header("Retry-After", &wait.to_string())]);
            Err(OpError::new(ErrorCode::RateLimited, format!("more than {limit} requests a minute: retry in {wait} s")))
        }
    }
}

/// `1000/min per key, 100/min per address`, for the start-up line.
pub(super) fn rate_limits(cfg: &Config) -> String {
    let per = |n: u32| if n == 0 { "none".to_string() } else { format!("{n}/min") };
    format!("{} per key, {} per address", per(cfg.rate_limit), per(cfg.rate_limit_anonymous))
}

/// A counting semaphore: at most `n` requests work on models at once (`-j`).
pub(super) struct Permits {
    free: Mutex<usize>,
    cv: Condvar,
}

pub(super) struct Permit<'a>(&'a Permits);

impl Permits {
    pub(super) fn new(n: usize) -> Permits {
        Permits { free: Mutex::new(n), cv: Condvar::new() }
    }
    pub(super) fn acquire(&self) -> Permit<'_> {
        let mut free = self.free.lock().unwrap_or_else(|e| e.into_inner());
        while *free == 0 {
            free = self.cv.wait(free).unwrap_or_else(|e| e.into_inner());
        }
        *free -= 1;
        Permit(self)
    }
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        *self.0.free.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        self.0.cv.notify_one();
    }
}

/// Request bodies held in memory at once, in all: past it, a request gets
/// `503 busy` (else 512 connections of 16 MB could take 8 GB).
const BODIES_BUDGET: usize = 64 << 20;
static BODIES: AtomicUsize = AtomicUsize::new(0);

/// Bytes of [`BODIES_BUDGET`] a request holds while it is answered.
pub(super) struct Held(usize);

impl Held {
    /// Hold `n` bytes, or `busy` when the bodies held are over the budget.
    pub(super) fn take(n: usize) -> Result<Held, OpError> {
        let held = Held(n);
        if BODIES.fetch_add(n, Ordering::Relaxed) + n > BODIES_BUDGET && n > 0 {
            return Err(OpError::new(ErrorCode::Busy, "too many large requests at once: retry"));
        }
        Ok(held)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        BODIES.fetch_sub(self.0, Ordering::Relaxed);
    }
}
