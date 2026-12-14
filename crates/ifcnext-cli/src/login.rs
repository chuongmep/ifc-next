//! Admin login (`ifcnext serve`): the admin's username and password are in
//! the configuration (`IFCNEXT_ADMIN_USER`, `IFCNEXT_ADMIN_PASSWORD`), and
//! `POST /api/v1/auth/login` trades them for an access token that works as
//! the server's token for 12 hours. Members get API keys from the admin
//! (see [`crate::access`]), not logins.
//!
//! An access token is `ifa_<expiry>_<nonce>_<signature>`: the expiry (Unix
//! seconds) and a random nonce, signed with HMAC-SHA256. Nothing is kept per
//! token: the signing key is made from a random secret kept in the store
//! (`.ifcnext/login/secret.json`) and the username and password, so a token
//! works after a restart and on every server of the same store, a guessed
//! token cannot be signed, a leaked token says nothing about the password,
//! and changing the password ends every token at once.

use crate::files::Store;
use crate::registry::Registry;
use hmac::{Hmac, Mac};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};

pub const TOKEN_PREFIX: &str = "ifa_";
/// How long an access token works.
pub const SESSION_SECS: u64 = 12 * 3600;
/// Login attempts a minute per client address (right or wrong).
pub const ATTEMPTS_PER_MINUTE: u32 = 10;
/// Shortest password accepted on a server other machines can reach.
pub const MIN_PASSWORD_LEN: usize = 12;

const SECRET_DIR: &str = ".ifcnext/login";

/// The admin of a server, as configured.
pub struct Admin {
    pub user: String,
    /// SHA-256 of the password, compared in constant time.
    password: [u8; 32],
    /// The signing key of access tokens.
    key: [u8; 32],
}

impl Admin {
    /// `secret`: random bytes shared by the servers of a store ([`store_secret`]).
    pub fn new(user: &str, password: &str, secret: &[u8]) -> Admin {
        let mut mac = Hmac::<Sha256>::new_from_slice(secret).expect("any key length");
        mac.update(b"ifcnext admin login\0");
        mac.update(user.as_bytes());
        mac.update(b"\0");
        mac.update(password.as_bytes());
        Admin { user: user.to_string(), password: Sha256::digest(password.as_bytes()).into(), key: mac.finalize().into_bytes().into() }
    }

    /// Whether `user` and `password` are the admin's (the time does not tell which was wrong).
    pub fn check(&self, user: &str, password: &str) -> bool {
        let user_ok = ct_eq(Sha256::digest(user.as_bytes()).as_slice(), Sha256::digest(self.user.as_bytes()).as_slice());
        let password_ok = ct_eq(Sha256::digest(password.as_bytes()).as_slice(), &self.password);
        user_ok & password_ok
    }

    /// A new access token: `(token, expires_at)`.
    pub fn issue(&self) -> (String, String) {
        let exp = now() + SESSION_SECS;
        let mut nonce = [0u8; 16];
        getrandom::getrandom(&mut nonce).expect("the system's random source");
        let body = format!("{exp}_{}", hex(&nonce));
        (format!("{TOKEN_PREFIX}{body}_{}", self.sign(&body)), crate::remote::utc_after(SESSION_SECS))
    }

    /// The expiry (Unix seconds) of `token`, if it is one of this admin's and still works.
    pub fn verify(&self, token: &str) -> Option<u64> {
        let rest = token.strip_prefix(TOKEN_PREFIX)?;
        let (body, sig) = rest.rsplit_once('_')?;
        let exp: u64 = body.split_once('_')?.0.parse().ok()?;
        (ct_eq(self.sign(body).as_bytes(), sig.as_bytes()) && exp > now()).then_some(exp)
    }

    fn sign(&self, body: &str) -> String {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.key).expect("any key length");
        mac.update(body.as_bytes());
        hex(&mac.finalize().into_bytes())
    }
}

/// Why `password` is too weak for a server other machines can reach.
pub fn weak_password(password: &str) -> Option<String> {
    const PLACEHOLDERS: &[&str] = &["change-me-please", "changemeplease", "password1234", "administrator", "admin-password"];
    if PLACEHOLDERS.iter().any(|p| password.eq_ignore_ascii_case(p)) {
        return Some("is a placeholder".into());
    }
    if password.chars().count() < MIN_PASSWORD_LEN {
        return Some(format!("is shorter than {MIN_PASSWORD_LEN} characters"));
    }
    None
}

/// The random secret of a store's logins, made the first time. `None` (a
/// read-only store): a secret of this process, so tokens end with it.
pub fn store_secret(st: Option<Store>) -> Vec<u8> {
    let fresh = || {
        let mut b = vec![0u8; 32];
        getrandom::getrandom(&mut b).expect("the system's random source");
        b
    };
    let Some(st) = st else { return fresh() };
    let reg = Registry::new(SECRET_DIR);
    let read = |reg: &Registry| reg.get(st, "secret").ok().flatten().and_then(|v| v["secret"].as_str().and_then(unhex));
    if let Some(s) = read(&reg) {
        return s;
    }
    let made = fresh();
    if reg.put(st, "secret", &json!({"secret": hex(&made)})).is_err() {
        log::warn!(target: "ifcnext::http", "cannot keep the login secret in the store: access tokens end when the server stops");
        return made;
    }
    // two servers starting at once: the one kept is the one every server uses
    read(&Registry::new(SECRET_DIR)).unwrap_or(made)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    (s.len() == 64).then_some(())?;
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

/// Constant-time comparison (the time depends on the length of `a` only).
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    let mut d = a.len() ^ b.len();
    for (i, x) in a.iter().enumerate() {
        d |= (x ^ b.get(i).copied().unwrap_or(0)) as usize;
    }
    d == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_signed_and_end() {
        let a = Admin::new("admin", "a long password here", b"secret one");
        assert!(a.check("admin", "a long password here"));
        assert!(!a.check("admin", "a long password herE") && !a.check("Admin", "a long password here"));
        let (t, exp) = a.issue();
        assert!(t.starts_with(TOKEN_PREFIX) && exp.ends_with('Z'));
        assert!(a.verify(&t).is_some());
        // another password, another store, a changed or a past token: refused
        assert!(Admin::new("admin", "another long password", b"secret one").verify(&t).is_none());
        assert!(Admin::new("admin", "a long password here", b"secret two").verify(&t).is_none());
        let (body, sig) = t.rsplit_once('_').unwrap();
        let mut forged = sig.to_string();
        forged.replace_range(0..1, if sig.starts_with('0') { "1" } else { "0" });
        assert!(a.verify(&format!("{body}_{forged}")).is_none());
        let past = format!("1_{}", "00".repeat(16));
        assert!(a.verify(&format!("{TOKEN_PREFIX}{past}_{}", a.sign(&past))).is_none(), "expired");
        assert!(a.verify("ifa_x").is_none() && a.verify("ifk_1_2").is_none() && a.verify("").is_none());
    }

    #[test]
    fn passwords_and_secrets() {
        assert!(weak_password("short").is_some() && weak_password("Password1234").is_some());
        assert!(weak_password("correct horse battery").is_none());
        let root = std::env::temp_dir().join(format!("ifcnext_login_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let s1 = store_secret(Some(Store::Local(&root)));
        assert_eq!(s1, store_secret(Some(Store::Local(&root))), "kept in the store");
        assert_eq!(s1.len(), 32);
        assert_ne!(store_secret(None), store_secret(None));
        let _ = std::fs::remove_dir_all(&root);
    }
}
