//! Host name from a client's first QUIC packets (RFC 9000/9001, v2 RFC 9369).
//!
//! Initial packets are encrypted with keys derived from the connection ID
//! they carry, so any observer can read the ClientHello inside. Browsers put
//! its pieces in shuffled CRYPTO frames and, with post-quantum keys, spread
//! them over two datagrams.

use super::{client_hello_host, Found, Reader};
use ring::{aead, hkdf};

struct Version {
    salt: [u8; 20],
    /// HKDF label prefix and the long-header type bits of an Initial packet.
    label: &'static str,
    initial: u8,
}

fn version(number: usize) -> Option<Version> {
    match number {
        1 => Some(Version {
            salt: [
                0x38, 0x76, 0x2c, 0xf7, 0xf5, 0x59, 0x34, 0xb3, 0x4d, 0x17, 0x9a, 0xe6, 0xa4, 0xc8,
                0x0c, 0xad, 0xcc, 0xbb, 0x7f, 0x0a,
            ],
            label: "quic",
            initial: 0,
        }),
        0x6b33_43cf => Some(Version {
            salt: [
                0x0d, 0xed, 0xe3, 0xde, 0xf7, 0x00, 0xa6, 0xdb, 0x81, 0x93, 0x81, 0xbe, 0x6e, 0x26,
                0x9d, 0xcb, 0xf9, 0xbd, 0x2e, 0xd9,
            ],
            label: "quicv2",
            initial: 1,
        }),
        _ => None,
    }
}

pub(super) struct Keys {
    pub key: [u8; 16],
    pub iv: [u8; 12],
    pub hp: [u8; 16],
}

struct Len(usize);
impl hkdf::KeyType for Len {
    fn len(&self) -> usize {
        self.0
    }
}

/// TLS 1.3 HKDF-Expand-Label with an empty context.
fn expand<const N: usize>(prk: &hkdf::Prk, label: &str) -> Option<[u8; N]> {
    let mut out = [0u8; N];
    let len = (N as u16).to_be_bytes();
    let name_len = [(6 + label.len()) as u8];
    let info = [&len[..], &name_len, b"tls13 ", label.as_bytes(), &[0]];
    prk.expand(&info, Len(N)).ok()?.fill(&mut out).ok()?;
    Some(out)
}

fn client_keys(version: &Version, dcid: &[u8]) -> Option<Keys> {
    let initial = hkdf::Salt::new(hkdf::HKDF_SHA256, &version.salt).extract(dcid);
    let secret: [u8; 32] = expand(&initial, "client in")?;
    let client = hkdf::Prk::new_less_safe(hkdf::HKDF_SHA256, &secret);
    Some(Keys {
        key: expand(&client, &format!("{} key", version.label))?,
        iv: expand(&client, &format!("{} iv", version.label))?,
        hp: expand(&client, &format!("{} hp", version.label))?,
    })
}

/// Client Initial keys of QUIC v1, for tests that build packets.
#[cfg(test)]
pub(super) fn v1_keys(dcid: &[u8]) -> Keys {
    client_keys(&version(1).unwrap(), dcid).unwrap()
}

fn varint(r: &mut Reader<'_>) -> Option<usize> {
    let first = *r.0.first()?;
    let bytes = 1usize << (first >> 6);
    let raw = r
        .take(bytes)?
        .iter()
        .fold(0u64, |n, b| (n << 8) | u64::from(*b));
    let masked = raw & ((1u64 << (bytes * 8 - 2)) - 1);
    usize::try_from(masked).ok()
}

/// Decrypt every client Initial packet in one datagram and pass its CRYPTO
/// frames on. `None` when the datagram is not a QUIC Initial at all.
fn crypto_frames(datagram: &[u8], mut each: impl FnMut(usize, &[u8])) -> Option<()> {
    let mut rest = datagram;
    let mut any = false;
    while rest.first().is_some_and(|b| b & 0xc0 == 0xc0) {
        let packet = rest;
        let mut r = Reader(packet);
        let Some(end) = (|| {
            let first = r.uint(1)?;
            let version = version(r.uint(4)?)?;
            let dcid = r.vector(1)?;
            r.vector(1)?; // source connection id
            if (first >> 4) & 3 != usize::from(version.initial) {
                return None;
            }
            let token = varint(&mut r)?;
            r.take(token)?;
            let len = varint(&mut r)?;
            let pn_at = packet.len() - r.0.len();
            let end = pn_at.checked_add(len)?;
            let plain = decrypt(packet.get(..end)?, pn_at, &client_keys(&version, dcid)?)?;
            read_frames(&plain, &mut each);
            Some(end)
        })() else {
            break;
        };
        any = true;
        rest = &packet[end..];
    }
    any.then_some(())
}

fn decrypt(packet: &[u8], pn_at: usize, keys: &Keys) -> Option<Vec<u8>> {
    let sample = packet.get(pn_at + 4..pn_at + 20)?;
    let mask = aead::quic::HeaderProtectionKey::new(&aead::quic::AES_128, &keys.hp)
        .ok()?
        .new_mask(sample)
        .ok()?;
    let mut header = packet[..pn_at + 4].to_vec();
    header[0] ^= mask[0] & 0x0f;
    let pn_len = usize::from(header[0] & 3) + 1;
    header.truncate(pn_at + pn_len);
    let mut nonce = keys.iv;
    for i in 0..pn_len {
        header[pn_at + i] ^= mask[1 + i];
        // A client's first packets have small numbers, sent untruncated.
        nonce[12 - pn_len + i] ^= header[pn_at + i];
    }
    let mut body = packet[pn_at + pn_len..].to_vec();
    let key = aead::UnboundKey::new(&aead::AES_128_GCM, &keys.key).ok()?;
    let len = aead::LessSafeKey::new(key)
        .open_in_place(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(&header),
            &mut body,
        )
        .ok()?
        .len();
    body.truncate(len);
    Some(body)
}

fn read_frames(plain: &[u8], each: &mut impl FnMut(usize, &[u8])) {
    let mut r = Reader(plain);
    while let Some(kind) = r.uint(1) {
        match kind {
            0 | 1 => {} // PADDING, PING
            6 => {
                let frame = (|| {
                    let at = varint(&mut r)?;
                    let len = varint(&mut r)?;
                    Some((at, r.take(len)?))
                })();
                let Some((at, data)) = frame else { return };
                each(at, data);
            }
            // Nothing else precedes the handshake in a first flight.
            _ => return,
        }
    }
}

/// Host named by the datagrams a client has sent so far.
pub(crate) fn initial_host(datagrams: &[Vec<u8>]) -> Found {
    /// Longest ClientHello worth putting together.
    const MAX_HELLO: usize = 16 * 1024;
    let mut pieces: Vec<(usize, Vec<u8>)> = Vec::new();
    let mut quic = false;
    for datagram in datagrams {
        quic |= crypto_frames(datagram, |at, data| {
            if at
                .checked_add(data.len())
                .is_some_and(|end| end <= MAX_HELLO)
            {
                pieces.push((at, data.to_vec()));
            }
        })
        .is_some();
    }
    if !quic {
        return Found::Nothing;
    }
    pieces.sort_by_key(|(at, _)| *at);
    let mut hello: Vec<u8> = Vec::new();
    for (at, data) in &pieces {
        if *at > hello.len() {
            break;
        }
        if let Some(new) = data.get(hello.len() - at..) {
            hello.extend_from_slice(new);
        }
    }
    client_hello_host(&hello)
}
