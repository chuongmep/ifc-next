//! Random numbers for keys, tokens and ids, and comparing secrets.

use crate::hex;

/// `N` bytes of the system's random source.
pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).expect("the system's random source");
    bytes
}

/// `N` random bytes, as lower-case hexadecimal.
pub fn random_hex<const N: usize>() -> String {
    hex::encode(&random_bytes::<N>())
}

/// Whether `given` (sent by the client) is `secret`, in constant time: the
/// time depends only on the length of `given`, never on the secret's bytes or
/// length. An empty secret equals nothing.
pub fn is_same_secret(given: &[u8], secret: &[u8]) -> bool {
    if secret.is_empty() {
        return false;
    }
    let mut diff = u8::from(given.len() != secret.len());
    for (i, g) in given.iter().enumerate() {
        diff |= g ^ secret[i % secret.len()];
    }
    std::hint::black_box(diff) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_compared_whole() {
        assert!(is_same_secret(b"Bearer abc", b"Bearer abc"));
        assert!(!is_same_secret(b"Bearer abd", b"Bearer abc"));
        assert!(!is_same_secret(b"Bearer ab", b"Bearer abc"));
        assert!(!is_same_secret(b"Bearer abcabc", b"Bearer abc"));
        assert!(!is_same_secret(b"abcabc", b"abc"), "the secret repeated");
        assert!(!is_same_secret(b"", b"abc") && !is_same_secret(b"x", b"") && !is_same_secret(b"", b""));
    }

    #[test]
    fn random_numbers_differ() {
        assert_ne!(random_bytes::<32>(), random_bytes::<32>());
        assert_eq!(random_hex::<8>().len(), 16);
    }
}
