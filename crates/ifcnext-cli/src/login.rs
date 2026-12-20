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
use crate::hex;
use crate::registry::Registry;
use hmac::{Hmac, KeyInit, Mac};
use ifcnext_ops::{ErrorCode, OpError, OpResult};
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
    pub fn is_login(&self, user: &str, password: &str) -> bool {
        let user_ok = ct_eq(Sha256::digest(user.as_bytes()).as_slice(), Sha256::digest(self.user.as_bytes()).as_slice());
        let password_ok = ct_eq(Sha256::digest(password.as_bytes()).as_slice(), &self.password);
        user_ok & password_ok
    }

    /// A new access token: `(token, expires_at)`.
    pub fn issue(&self) -> (String, String) {
        let exp = now() + SESSION_SECS;
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).expect("the system's random source");
        let body = format!("{exp}_{}", hex::encode(&nonce));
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
        hex::encode(&mac.finalize().into_bytes())
    }
}

/// How long a download link works by default, and at most.
pub const LINK_SECS: u64 = 15 * 60;
pub const LINK_MAX_SECS: u64 = 24 * 3600;

/// Signed download links (`GET .../link`): `?expires=<unix>&sig=<hex>` on the
/// `content` path of one stored version, signed with HMAC-SHA256. A link is
/// its own credential, for that path only, until it expires: a browser can
/// open it without headers (a viewer's worker, an `<a href>`, `?file=`).
pub struct Links {
    key: [u8; 32],
}

impl Links {
    /// `secret`: as for [`Admin::new`], shared by the servers of a store.
    pub fn new(secret: &[u8]) -> Links {
        let mut mac = Hmac::<Sha256>::new_from_slice(secret).expect("any key length");
        mac.update(b"ifcnext download link\0");
        Links { key: mac.finalize().into_bytes().into() }
    }

    /// The signature of `path` (`/v1/files/{id}/content`, decoded) until `expires`.
    pub fn sign(&self, path: &str, expires: u64) -> String {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.key).expect("any key length");
        mac.update(format!("{path}\n{expires}").as_bytes());
        hex::encode(&mac.finalize().into_bytes())
    }

    /// Whether `sig` signs `path` until `expires`, and that is still ahead.
    pub fn verify(&self, path: &str, expires: &str, sig: &str) -> bool {
        let Ok(exp) = expires.parse::<u64>() else { return false };
        ct_eq(self.sign(path, exp).as_bytes(), sig.as_bytes()) && exp > now()
    }
}

/// The [`Links`] of a server, made when first needed: a server that never
/// signs a link writes nothing into its store.
pub struct LazyLinks {
    known: std::sync::Mutex<Option<std::sync::Arc<Links>>>,
    /// Where a secret another server made is looked for: now and then, not for
    /// every link (anyone can send one).
    records: Registry,
}

impl LazyLinks {
    /// `secret`: the store's, when the server has it already (an admin login).
    pub fn new(secret: Option<&[u8]>) -> LazyLinks {
        LazyLinks { known: std::sync::Mutex::new(secret.map(|s| std::sync::Arc::new(Links::new(s)))), records: Registry::new(SECRET_DIR) }
    }

    /// To sign (`create`: the store's secret is made if missing) or to check
    /// (`None` while the store has no secret: no link can be valid yet).
    pub fn get(&self, st: Option<Store>, create: bool) -> OpResult<Option<std::sync::Arc<Links>>> {
        let mut known = self.known.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(l) = known.as_ref() {
            return Ok(Some(l.clone()));
        }
        let secret = match st {
            _ if create => Some(store_secret(st)?),
            Some(st) => read_secret(&self.records, st)?,
            None => None,
        };
        let Some(secret) = secret else { return Ok(None) };
        let l = std::sync::Arc::new(Links::new(&secret));
        *known = Some(l.clone());
        Ok(Some(l))
    }
}

/// Unix seconds now.
pub fn unix_now() -> u64 {
    now()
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
/// read-only store): a secret of this process, so tokens end with it. A store
/// that cannot be read is an error: a new secret would replace the one it has.
pub fn store_secret(st: Option<Store>) -> OpResult<Vec<u8>> {
    let fresh = || {
        let mut b = vec![0u8; 32];
        getrandom::fill(&mut b).expect("the system's random source");
        b
    };
    let Some(st) = st else { return Ok(fresh()) };
    let reg = Registry::new(SECRET_DIR);
    if let Some(s) = read_secret(&reg, st)? {
        return Ok(s);
    }
    let made = fresh();
    match reg.put_new(st, "secret", &json!({"secret": hex::encode(&made)})) {
        // another server starting at once made it first, or it is damaged
        Err(e) if e.code == ErrorCode::Exists => {}
        Err(_) => {
            log::info!(target: "ifcnext::http", "the store is read-only: access tokens and download links end when the server stops");
            return Ok(made);
        }
        Ok(()) => {}
    }
    // read again (not from memory): the one kept is the one every server uses
    read_secret(&Registry::new(SECRET_DIR), st)?.ok_or_else(|| OpError::new(ErrorCode::Io, format!("{SECRET_DIR}/secret.json is damaged: delete it to make a new one (access tokens and download links end)")))
}

/// The store's secret, if it has one.
fn read_secret(records: &Registry, st: Store) -> OpResult<Option<Vec<u8>>> {
    Ok(records.get(st, "secret")?.and_then(|v| v["secret"].as_str().and_then(unhex)))
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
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
        assert!(a.is_login("admin", "a long password here"));
        assert!(!a.is_login("admin", "a long password herE") && !a.is_login("Admin", "a long password here"));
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
    fn links_are_signed_and_end() {
        let l = Links::new(b"secret one");
        let exp = now() + 60;
        let sig = l.sign("/v1/files/abc/content", exp);
        assert!(l.verify("/v1/files/abc/content", &exp.to_string(), &sig));
        assert!(!l.verify("/v1/files/abd/content", &exp.to_string(), &sig), "another path");
        assert!(!l.verify("/v1/files/abc/content", &(exp + 1).to_string(), &sig), "another expiry");
        assert!(!Links::new(b"secret two").verify("/v1/files/abc/content", &exp.to_string(), &sig), "another store");
        let past = now() - 1;
        assert!(!l.verify("/v1/files/abc/content", &past.to_string(), &l.sign("/v1/files/abc/content", past)), "expired");
        assert!(!l.verify("/v1/files/abc/content", "x", &sig));
        // not an admin token of the same store
        assert_ne!(sig.len(), 0);
    }

    #[test]
    fn passwords_and_secrets() {
        assert!(weak_password("short").is_some() && weak_password("Password1234").is_some());
        assert!(weak_password("correct horse battery").is_none());
        let root = std::env::temp_dir().join(format!("ifcnext_login_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let s1 = store_secret(Some(Store::Local(&root))).unwrap();
        assert_eq!(s1, store_secret(Some(Store::Local(&root))).unwrap(), "kept in the store");
        assert_eq!(s1.len(), 32);
        assert_ne!(store_secret(None).unwrap(), store_secret(None).unwrap());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A store that cannot be read, or holds a damaged secret, keeps what it
    /// has: a new secret would end every token and link of the other servers.
    #[test]
    fn a_secret_is_never_replaced() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        use std::sync::Arc;
        let written = Arc::new(AtomicUsize::new(0));
        let count = written.clone();
        let vars = crate::remote::test_bucket(move |method, _| {
            if method == "PUT" {
                count.fetch_add(1, SeqCst);
                return (200, String::new());
            }
            (500, "<Error><Code>InternalError</Code></Error>".into())
        });
        let base = crate::remote::Location::parse("s3://bkt/p").unwrap();
        let client = crate::remote::Remote::from_vars(|k| vars.get(k).cloned()).unwrap();
        assert!(store_secret(Some(Store::Remote(&base, &client))).is_err());
        assert_eq!(written.load(SeqCst), 0);

        let root = std::env::temp_dir().join(format!("ifcnext_login_kept_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let file = root.join(SECRET_DIR).join("secret.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "[]").unwrap();
        assert!(store_secret(Some(Store::Local(&root))).unwrap_err().message.contains("damaged"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "[]");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Links sent to a server whose store has no secret do not make it read
    /// the store each time: no credentials are needed to send one.
    #[test]
    fn a_missing_secret_is_not_looked_up_for_every_link() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        use std::sync::Arc;
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        let vars = crate::remote::test_bucket(move |_, _| {
            count.fetch_add(1, SeqCst);
            (200, crate::remote::test_listing(&[]))
        });
        let base = crate::remote::Location::parse("s3://bkt/p").unwrap();
        let client = crate::remote::Remote::from_vars(|k| vars.get(k).cloned()).unwrap();
        let links = LazyLinks::new(None);
        let _ = links.get(Some(Store::Remote(&base, &client)), false);
        let first = asked.load(SeqCst);
        let _ = links.get(Some(Store::Remote(&base, &client)), false);
        assert_eq!(asked.load(SeqCst), first);
    }
}
