//! A tiny, stable, non-cryptographic hash (FNV-1a, 64 bit).
//!
//! Used for cache file names and integration identifiers, where the value
//! must stay the same across releases and platforms; `std`'s hasher does not
//! promise that.

pub fn fnv1a(data: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in data {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

pub fn short_hex(data: &[u8]) -> String {
    format!("{:016x}", fnv1a(data))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_vectors() {
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
    }
}
