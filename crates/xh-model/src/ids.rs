//! Stable record ids (FND-09): ULID strings, 26 characters of Crockford
//! base32 = 48-bit millisecond timestamp (10 chars) + 80 bits of caller
//! entropy (16 chars). Lexicographic order matches time order. The
//! entropy source is a parameter (never read inside core, G-11), so id
//! generation is deterministic under test.

use crate::time::Timestamp;

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

fn encode_bits(mut value: u128, out_len: usize, out: &mut Vec<u8>) {
    let mut chars = vec![0u8; out_len];
    for i in (0..out_len).rev() {
        chars[i] = ALPHABET[(value & 31) as usize];
        value >>= 5;
    }
    out.extend_from_slice(&chars);
}

/// A ULID for `now` with 10 bytes of caller entropy:
///
/// `new_ulid(now, rand)[..10]` encodes the low 48 bits of `now.unix_ms`
/// (clamped at 0) big-endian in base32; the last 16 chars encode
/// `rand` big-endian. Sorting ULIDs lexically sorts them by time.
pub fn new_ulid(now: Timestamp, rand: [u8; 10]) -> String {
    let ts = (now.unix_ms.max(0) as u64) & ((1u64 << 48) - 1);
    let mut rand128: u128 = 0;
    for b in rand {
        rand128 = (rand128 << 8) | b as u128;
    }
    let mut out: Vec<u8> = Vec::with_capacity(26);
    encode_bits(ts as u128, 10, &mut out);
    encode_bits(rand128, 16, &mut out);
    // encode_bits writes exactly out_len chars per segment: 10 + 16 = 26.
    String::from_utf8(out).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn shape_and_time_order() {
        let t0 = Timestamp::from_unix_ms(1_700_000_000_000, 0);
        let a = new_ulid(t0, [1u8; 10]);
        assert_eq!(a.len(), 26);
        assert!(a.bytes().all(|b| ALPHABET.contains(&b)));
        let later = Timestamp::from_unix_ms(1_700_000_000_001, 0);
        let b = new_ulid(later, [0u8; 10]);
        assert!(a < b, "later timestamp must sort after: {} !< {}", a, b);
        // Same millisecond, different entropy: distinct ids.
        let c = new_ulid(t0, [2u8; 10]);
        assert_ne!(a, c);
    }

    #[test]
    fn million_ulids_are_time_ordered_and_unique() {
        let base = Timestamp::from_unix_ms(1_700_000_000_000, 0);
        let mut seen: HashSet<String> = HashSet::with_capacity(1_000_000);
        let mut prev = String::new();
        for i in 0..1_000_000u64 {
            let now = Timestamp::from_unix_ms(base.unix_ms + i as i64, 0);
            let mut rand = [0u8; 10];
            rand[..8].copy_from_slice(&i.wrapping_mul(0x9E37_79B9_7F4A_7C15).to_be_bytes());
            rand[8] = (i & 0xff) as u8;
            rand[9] = ((i >> 8) & 0xff) as u8;
            let id = new_ulid(now, rand);
            assert!(id > prev, "order broke at {}: {} <= {}", i, id, prev);
            prev = id.clone();
            seen.insert(id);
        }
        assert_eq!(seen.len(), 1_000_000);
    }
}
