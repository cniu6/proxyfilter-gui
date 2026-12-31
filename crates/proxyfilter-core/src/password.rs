//! Salted Argon2id hashes for passwords that people choose.
//!
//! The stored text is `argon2id$<memory KiB>$<passes>$<lanes>$<salt>$<hash>`,
//! salt and hash in hexadecimal, so the cost can be raised later without
//! locking anyone out.

use argon2::{Algorithm, Argon2, Params, Version};
use zeroize::Zeroizing;

const MEMORY_KIB: u32 = 19 * 1024;
const PASSES: u32 = 2;
const LANES: u32 = 1;
const SALT_LEN: usize = 16;
const HASH_LEN: usize = 32;
/// Stored costs above these are refused, so an edited file cannot make one
/// sign-in attempt take all the memory or minutes of the processor.
const MAX_MEMORY_KIB: u32 = 256 * 1024;
const MAX_PASSES: u32 = 10;
const MAX_LANES: u32 = 4;

fn derive(
    password: &str,
    salt: &[u8],
    memory: u32,
    passes: u32,
    lanes: u32,
) -> Option<Zeroizing<[u8; HASH_LEN]>> {
    let params = Params::new(memory, passes, lanes, Some(HASH_LEN)).ok()?;
    let mut hash = Zeroizing::new([0u8; HASH_LEN]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt, &mut *hash)
        .ok()?;
    Some(hash)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if text.len() & 1 == 1 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok())
        .collect()
}

/// Hash `password` with a fresh random salt.
pub fn hash_password(password: &str) -> std::io::Result<String> {
    let mut salt = [0u8; SALT_LEN];
    getrandom::getrandom(&mut salt).map_err(|error| std::io::Error::other(error.to_string()))?;
    let hash = derive(password, &salt, MEMORY_KIB, PASSES, LANES)
        .ok_or_else(|| std::io::Error::other("password hash"))?;
    Ok(format!(
        "argon2id${MEMORY_KIB}${PASSES}${LANES}${}${}",
        hex(&salt),
        hex(&*hash)
    ))
}

/// Whether `password` is the one `stored` was made from. Text that is not such
/// a hash matches nothing.
pub fn verify_password(password: &str, stored: &str) -> bool {
    let check = || {
        let mut parts = stored.split('$');
        if parts.next()? != "argon2id" {
            return None;
        }
        let memory: u32 = parts.next()?.parse().ok()?;
        let passes: u32 = parts.next()?.parse().ok()?;
        let lanes: u32 = parts.next()?.parse().ok()?;
        let salt = unhex(parts.next()?)?;
        let wanted = unhex(parts.next()?)?;
        let too_costly = memory > MAX_MEMORY_KIB || passes > MAX_PASSES || lanes > MAX_LANES;
        if parts.next().is_some() || wanted.len() != HASH_LEN || too_costly {
            return None;
        }
        let found = derive(password, &salt, memory, passes, lanes)?;
        // Takes the same time wherever the first difference is.
        let difference = found
            .iter()
            .zip(&wanted)
            .fold(0u8, |all, (a, b)| all | (a ^ b));
        Some(difference == 0)
    };
    check().unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::made_up;

    #[test]
    fn only_the_same_password_matches_and_salts_differ() {
        // Three-byte characters, as a password need not be ASCII.
        let chosen: String = made_up()
            .chars()
            .filter_map(|digit| char::from_u32(0x4e00 + u32::from(digit)))
            .collect();
        let first = hash_password(&chosen).unwrap();
        let second = hash_password(&chosen).unwrap();
        assert!(first.starts_with("argon2id$19456$2$1$"), "{first}");
        assert_ne!(first, second);
        assert!(!first.contains(&chosen));
        assert!(verify_password(&chosen, &first));
        assert!(!verify_password(&format!("{chosen} "), &first));
        let none = String::new();
        assert!(!verify_password(&none, &first));
    }

    #[test]
    fn what_is_not_a_hash_matches_nothing() {
        let tried = made_up();
        for stored in [
            "",
            "secret",
            "argon2id$19456$2$1$00$00",
            "argon2id$4294967295$2$1$00112233445566778899aabbccddeeff$00",
            "argon2id$19456$2$1$zz$zz",
        ] {
            assert!(!verify_password(&tried, stored), "{stored}");
        }
    }
}
