//! IFC GlobalIds: 128-bit identifiers written as 22 characters of IFC's own
//! base-64 alphabet (`0-9A-Za-z_$`).

use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};

const CHARS: &[u8; 64] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz_$";

/// Compress a 128-bit value (e.g. a UUID) to the 22-character IFC form.
pub fn compress(v: u128) -> String {
    let mut out = [0u8; 22];
    // first character holds the top 2 bits, the other 21 hold 6 bits each
    out[0] = CHARS[(v >> 126) as usize];
    for (i, c) in out[1..].iter_mut().enumerate() {
        let shift = 120 - 6 * i as u32;
        *c = CHARS[((v >> shift) & 63) as usize];
    }
    String::from_utf8(out.to_vec()).expect("ascii")
}

/// Expand a 22-character IFC GlobalId; `None` when malformed.
pub fn expand(s: &str) -> Option<u128> {
    let b = s.as_bytes();
    if b.len() != 22 {
        return None;
    }
    let mut v: u128 = 0;
    for (i, &c) in b.iter().enumerate() {
        let d = CHARS.iter().position(|&x| x == c)? as u128;
        if i == 0 && d > 3 {
            return None;
        }
        v = (v << 6) | d;
    }
    Some(v)
}

/// Is `s` a well-formed IFC GlobalId?
pub fn is_valid(s: &str) -> bool {
    expand(s).is_some()
}

/// Parse a UUID in `8-4-4-4-12` hex form (dashes optional).
pub fn parse_uuid(s: &str) -> Option<u128> {
    let hex: String = s.chars().filter(|c| *c != '-').collect();
    if hex.len() != 32 {
        return None;
    }
    u128::from_str_radix(&hex, 16).ok()
}

/// Mark a 128-bit value as an RFC 4122 UUID of the given version.
fn uuid_bits(v: u128, version: u128) -> u128 {
    let v = (v & !(0xF << 76)) | (version << 76);
    (v & !(0x3 << 62)) | (0x2 << 62)
}

/// A fresh random GlobalId (UUID v4 bits; randomness from the OS-seeded
/// hasher keys plus a process-wide counter, so no dependency is needed).
pub fn new() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    let half = |salt: u64| {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(salt);
        h.write_u64(n);
        h.write_u64(t);
        h.write_u32(std::process::id());
        h.finish()
    };
    compress(uuid_bits(((half(1) as u128) << 64) | half(2) as u128, 4))
}

/// A deterministic GlobalId derived from a stable key (for example a host
/// application's element id): re-exporting the same element yields the same
/// GlobalId. 128-bit FNV-1a with a final avalanche, version-5-style bits.
pub fn from_key(key: &str) -> String {
    const PRIME: u128 = 0x0000000001000000000000000000013B;
    let mut h: u128 = 0x6C62272E07BB014262B821756295C58D;
    for b in key.as_bytes() {
        h ^= *b as u128;
        h = h.wrapping_mul(PRIME);
    }
    // avalanche the low bits into the high ones (FNV mixes poorly upwards)
    let mut x = h;
    x ^= x >> 67;
    x = x.wrapping_mul(0x9E3779B97F4A7C15F39CC0605CEDC835);
    x ^= x >> 59;
    x = x.wrapping_mul(0xD6E8FEB86659FD93C2B2AE3D27D4EB4F);
    x ^= x >> 64;
    compress(uuid_bits(x, 5))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_values() {
        assert_eq!(compress(0), "0000000000000000000000");
        assert_eq!(compress(u128::MAX), "3$$$$$$$$$$$$$$$$$$$$$");
        // same layout as IfcOpenShell's guid.compress: the first byte gives
        // two characters (2 + 6 bits), then each 3 bytes give 4 characters
        assert_eq!(compress(1 << 120), "0100000000000000000000");
        assert_eq!(compress(1 << 126), "1000000000000000000000");
        assert_eq!(compress(63), "000000000000000000000$");
        let u = parse_uuid("1a9f37b6-5f0b-4c4e-8e1c-3a9b2f6a0c11").unwrap();
        assert_eq!(expand(&compress(u)), Some(u));
    }

    #[test]
    fn roundtrip_and_shape() {
        for _ in 0..1000 {
            let g = new();
            assert_eq!(g.len(), 22);
            assert!(is_valid(&g), "{g}");
            assert_eq!(compress(expand(&g).unwrap()), g);
        }
        assert_ne!(new(), new());
        assert!(!is_valid("4000000000000000000000"));
        assert!(!is_valid("short"));
    }

    #[test]
    fn stable_keys() {
        assert_eq!(from_key("revit:1234"), from_key("revit:1234"));
        assert_ne!(from_key("revit:1234"), from_key("revit:1235"));
        let mut seen = std::collections::HashSet::new();
        for i in 0..20_000 {
            assert!(seen.insert(from_key(&format!("e{i}"))));
        }
    }
}
