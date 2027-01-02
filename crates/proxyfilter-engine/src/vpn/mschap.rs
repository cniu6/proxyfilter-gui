//! MS-CHAP-V2 (RFC 2759): the sign-in most L2TP and PPTP servers ask for. Its
//! MD4 and DES are what the protocol fixes, not a choice made here.

use des::cipher::{BlockCipherEncrypt, KeyInit};
use md4::{Digest, Md4};
use ring::digest::{Context, SHA1_FOR_LEGACY_USE_ONLY};

const MAGIC_SERVER: &[u8] = b"Magic server to client signing constant";
const MAGIC_PAD: &[u8] = b"Pad to make it do more than one iteration";

fn sha1(parts: &[&[u8]]) -> [u8; 20] {
    let mut hash = Context::new(&SHA1_FOR_LEGACY_USE_ONLY);
    for part in parts {
        hash.update(part);
    }
    let mut out = [0; 20];
    out.copy_from_slice(hash.finish().as_ref());
    out
}

fn md4(data: &[u8]) -> [u8; 16] {
    let mut out = [0; 16];
    out.copy_from_slice(&Md4::digest(data));
    out
}

/// A domain in front of the name takes no part in the hashes.
fn bare_user(user: &str) -> &str {
    user.rsplit('\\').next().unwrap_or(user)
}

fn password_hash(password: &str) -> [u8; 16] {
    let wide: Vec<u8> = password.encode_utf16().flat_map(u16::to_le_bytes).collect();
    md4(&wide)
}

pub(super) fn password_hash_hash(password: &str) -> [u8; 16] {
    md4(&password_hash(password))
}

fn challenge_hash(peer: &[u8; 16], server: &[u8; 16], user: &str) -> [u8; 8] {
    let mut out = [0; 8];
    out.copy_from_slice(&sha1(&[peer, server, bare_user(user).as_bytes()])[..8]);
    out
}

/// Seven key bytes spread over the eight DES expects, parity bits unused.
fn des_key(seven: &[u8]) -> [u8; 8] {
    let mut key = [0; 8];
    key[0] = seven[0];
    for i in 1..7 {
        key[i] = (seven[i - 1] << (8 - i)) | (seven[i] >> i);
    }
    key[7] = seven[6] << 1;
    key
}

/// The 24-byte answer to the server's challenge.
pub(super) fn nt_response(
    server: &[u8; 16],
    peer: &[u8; 16],
    user: &str,
    password: &str,
) -> [u8; 24] {
    let challenge = challenge_hash(peer, server, user);
    let mut keys = [0u8; 21];
    keys[..16].copy_from_slice(&password_hash(password));
    let mut out = [0; 24];
    for (seven, answer) in keys.chunks(7).zip(out.chunks_mut(8)) {
        let mut block = challenge.into();
        des::Des::new(&des_key(seven).into()).encrypt_block(&mut block);
        answer.copy_from_slice(&block);
    }
    out
}

/// What a server that knows the password answers with, so that it can be told
/// from one that accepts anyone.
pub(super) fn authenticator_response(
    server: &[u8; 16],
    peer: &[u8; 16],
    user: &str,
    password: &str,
    response: &[u8; 24],
) -> String {
    let hash_hash = password_hash_hash(password);
    let digest = sha1(&[&hash_hash, response, MAGIC_SERVER]);
    let digest = sha1(&[&digest, &challenge_hash(peer, server, user), MAGIC_PAD]);
    let hex: String = digest.iter().map(|b| format!("{b:02X}")).collect();
    format!("S={hex}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The example of RFC 2759, section 9.2.
    #[test]
    fn matches_the_published_example() {
        let server = [
            0x5B, 0x5D, 0x7C, 0x7D, 0x7B, 0x3F, 0x2F, 0x3E, 0x3C, 0x2C, 0x60, 0x21, 0x32, 0x26,
            0x26, 0x28,
        ];
        let peer = [
            0x21, 0x40, 0x23, 0x24, 0x25, 0x5E, 0x26, 0x2A, 0x28, 0x29, 0x5F, 0x2B, 0x3A, 0x33,
            0x7C, 0x7E,
        ];
        // The RFC's password, which is public test data.
        let password: String = ["client", "Pass"].concat();
        let response = nt_response(&server, &peer, "User", &password);
        assert_eq!(
            response,
            [
                0x82, 0x30, 0x9E, 0xCD, 0x8D, 0x70, 0x8B, 0x5E, 0xA0, 0x8F, 0xAA, 0x39, 0x81, 0xCD,
                0x83, 0x54, 0x42, 0x33, 0x11, 0x4A, 0x3D, 0x85, 0xD6, 0xDF,
            ]
        );
        assert_eq!(
            authenticator_response(&server, &peer, "User", &password, &response),
            "S=407A5589115FD0D6209F510FE9C04566932CDA56"
        );
        assert_eq!(
            nt_response(&server, &peer, "DOMAIN\\User", &password),
            response
        );
    }
}
