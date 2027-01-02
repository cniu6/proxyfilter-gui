//! Shadowsocks AEAD (SIP004) client: `aes-128-gcm`, `aes-256-gcm` and
//! `chacha20-ietf-poly1305`.
//!
//! * Master key: OpenSSL `EVP_BytesToKey` (MD5, no salt, one round) of the
//!   password.
//! * Per direction a random salt (key sized) opens the stream; the session
//!   key is HKDF-SHA1(master, salt, info `ss-subkey`).
//! * Stream payload is chunked: `[AEAD(2-byte big-endian length)][AEAD(data)]`
//!   with data at most `0x3FFF` bytes; both seals use a 12-byte little-endian
//!   counter nonce that increments after every seal/open.
//! * The first plaintext bytes of the client stream are the target address:
//!   `ATYP(1|3|4) ADDR PORT`.
//! * UDP packets are `salt || AEAD(addr || data)` with a zero nonce and a fresh
//!   salt per packet.
//!
//! Keys and passwords never appear in errors.

use super::Io;
use anyhow::{ensure, Result};
use md5::{Digest, Md5};
use proxyfilter_core::ShadowsocksCipher;
use ring::aead::{self, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::hkdf;
use ring::rand::SystemRandom;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::pin::Pin;
use std::task::{ready, Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, ReadBuf};

/// Authentication tag appended by every supported AEAD.
pub const TAG_LEN: usize = 16;
/// Largest plaintext in one stream chunk.
pub const MAX_CHUNK: usize = 0x3fff;
/// Maximum IPv4 UDP datagram payload size on the wire (65535 - 20 IP - 8 UDP).
pub const MAX_UDP_PACKET: usize = 65_507;

/// `EVP_BytesToKey(MD5)` as used for Shadowsocks master keys.
pub fn master_key(password: &str, len: usize) -> Vec<u8> {
    let mut key = Vec::with_capacity(len + 16);
    let mut previous: Vec<u8> = Vec::new();
    while key.len() < len {
        let mut hash = Md5::new();
        hash.update(&previous);
        hash.update(password.as_bytes());
        previous = hash.finalize().to_vec();
        key.extend_from_slice(&previous);
    }
    key.truncate(len);
    key
}

struct KeyLen(usize);

impl hkdf::KeyType for KeyLen {
    fn len(&self) -> usize {
        self.0
    }
}

/// Session subkey for one direction.
pub fn subkey(master: &[u8], salt: &[u8]) -> Vec<u8> {
    let prk = hkdf::Salt::new(hkdf::HKDF_SHA1_FOR_LEGACY_USE_ONLY, salt).extract(master);
    let mut out = vec![0u8; master.len()];
    prk.expand(&[b"ss-subkey"], KeyLen(master.len()))
        .and_then(|okm| okm.fill(&mut out))
        .expect("HKDF-SHA1 can produce 16 or 32 bytes");
    out
}

fn algorithm(cipher: ShadowsocksCipher) -> &'static aead::Algorithm {
    match cipher {
        ShadowsocksCipher::Aes128Gcm => &aead::AES_128_GCM,
        ShadowsocksCipher::Aes256Gcm => &aead::AES_256_GCM,
        ShadowsocksCipher::Chacha20IetfPoly1305 => &aead::CHACHA20_POLY1305,
    }
}

fn key_for(cipher: ShadowsocksCipher, subkey: &[u8]) -> LessSafeKey {
    LessSafeKey::new(
        UnboundKey::new(algorithm(cipher), subkey).expect("subkey length matches the cipher"),
    )
}

fn random_salt(len: usize) -> Vec<u8> {
    debug_assert!(len <= 32);
    ring::rand::generate::<[u8; 32]>(&SystemRandom::new())
        .expect("the system random source is available")
        .expose()[..len]
        .to_vec()
}

const NONCE_LIMIT: u128 = 1u128 << 96;

struct StreamNonce(u128);

impl StreamNonce {
    fn next(&mut self) -> io::Result<Nonce> {
        if self.0 >= NONCE_LIMIT {
            return Err(io::Error::other("Shadowsocks AEAD stream nonce exhausted"));
        }
        let bytes = self.0.to_le_bytes();
        self.0 += 1;
        Ok(Nonce::try_assume_unique_for_key(&bytes[..12]).expect("12-byte counter nonce"))
    }
}

fn auth_failed() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Shadowsocks authentication failed (wrong password or cipher?)",
    )
}

struct Sealer {
    key: LessSafeKey,
    nonce: StreamNonce,
}

impl Sealer {
    fn new(cipher: ShadowsocksCipher, subkey: &[u8]) -> Self {
        Self {
            key: key_for(cipher, subkey),
            nonce: StreamNonce(0),
        }
    }

    /// Append `ciphertext || tag` of `plain` to `out`.
    fn seal(&mut self, plain: &[u8], out: &mut Vec<u8>) -> io::Result<()> {
        let nonce = self.nonce.next()?;
        let start = out.len();
        out.extend_from_slice(plain);
        let tag = self
            .key
            .seal_in_place_separate_tag(nonce, Aad::empty(), &mut out[start..])
            .expect("sealing a bounded chunk cannot fail");
        out.extend_from_slice(tag.as_ref());
        Ok(())
    }
}

struct Opener {
    key: LessSafeKey,
    nonce: StreamNonce,
}

impl Opener {
    fn new(cipher: ShadowsocksCipher, subkey: &[u8]) -> Self {
        Self {
            key: key_for(cipher, subkey),
            nonce: StreamNonce(0),
        }
    }

    /// Decrypt `ciphertext || tag` in place and return the plaintext prefix.
    fn open<'a>(&mut self, data: &'a mut [u8]) -> io::Result<&'a mut [u8]> {
        let nonce = self.nonce.next()?;
        self.key
            .open_in_place(nonce, Aad::empty(), data)
            .map_err(|_| auth_failed())
    }
}

/// `ATYP ADDR PORT` for `host:port`; names stay names for the server to resolve.
pub fn encode_address(host: &str, port: u16) -> Result<Vec<u8>> {
    let host = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    let mut out = Vec::with_capacity(host.len() + 4);
    match host.parse::<IpAddr>().map(|ip| ip.to_canonical()) {
        Ok(IpAddr::V4(ip)) => {
            out.push(1);
            out.extend_from_slice(&ip.octets());
        }
        Ok(IpAddr::V6(ip)) => {
            out.push(4);
            out.extend_from_slice(&ip.octets());
        }
        Err(_) => {
            ensure!(
                !host.is_empty() && host.len() <= 255,
                "invalid Shadowsocks target"
            );
            out.extend_from_slice(&[3, u8::try_from(host.len())?]);
            out.extend_from_slice(host.as_bytes());
        }
    }
    out.extend_from_slice(&port.to_be_bytes());
    Ok(out)
}

/// Parse `ATYP ADDR PORT` from the front of `data`; returns the target and the
/// number of bytes it occupied.
pub fn decode_address(data: &[u8]) -> Option<((String, u16), usize)> {
    let (host, used) = match *data.first()? {
        1 => {
            let b: [u8; 4] = data.get(1..5)?.try_into().ok()?;
            (Ipv4Addr::from(b).to_string(), 5)
        }
        4 => {
            let b: [u8; 16] = data.get(1..17)?.try_into().ok()?;
            (IpAddr::V6(Ipv6Addr::from(b)).to_canonical().to_string(), 17)
        }
        3 => {
            let len = usize::from(*data.get(1)?);
            if len == 0 {
                return None;
            }
            let name = std::str::from_utf8(data.get(2..2 + len)?).ok()?;
            let normalized = name.trim_end_matches('.').to_ascii_lowercase();
            if normalized.is_empty() {
                return None;
            }
            (normalized, 2 + len)
        }
        _ => return None,
    };
    let port = u16::from_be_bytes(data.get(used..used + 2)?.try_into().ok()?);
    if port == 0 {
        return None;
    }
    Some(((host, port), used + 2))
}

enum Stage {
    Salt,
    Length,
    Payload(usize),
}

/// Maximum plaintext coalesced into one outbound TCP write (~64 KiB = 4 frames).
const MAX_WRITE_BATCH: usize = 4 * MAX_CHUNK;
const INITIAL_RX_BUF: usize = 20 * 1024;
const MAX_RX_BUF: usize = 64 * 1024;

/// A Shadowsocks AEAD stream over `S`. The same type serves both directions
/// of a connection: it seals what is written and opens what is read.
pub struct ShadowsocksStream<S> {
    inner: S,
    cipher: ShadowsocksCipher,
    key: Vec<u8>,
    sealer: Option<Sealer>,
    out: Vec<u8>,
    out_pos: usize,
    opener: Option<Opener>,
    rx: Vec<u8>,
    rx_pos: usize,
    rx_len: usize,
    stage: Stage,
    plain: Vec<u8>,
    plain_pos: usize,
    read_err: Option<(io::ErrorKind, &'static str)>,
}

impl<S> ShadowsocksStream<S> {
    /// Frame `inner` with a key derived from `password`.
    pub fn new(inner: S, cipher: ShadowsocksCipher, password: &str) -> Self {
        Self {
            inner,
            cipher,
            key: master_key(password, cipher.key_len()),
            sealer: None,
            out: Vec::new(),
            out_pos: 0,
            opener: None,
            rx: Vec::new(),
            rx_pos: 0,
            rx_len: 0,
            stage: Stage::Salt,
            plain: Vec::new(),
            plain_pos: 0,
            read_err: None,
        }
    }

    fn seal_chunk(&mut self, plain: &[u8]) -> io::Result<()> {
        let sealer = match &mut self.sealer {
            Some(sealer) => sealer,
            none => {
                let salt = random_salt(self.cipher.key_len());
                self.out.extend_from_slice(&salt);
                none.insert(Sealer::new(self.cipher, &subkey(&self.key, &salt)))
            }
        };
        // `plain.len() <= MAX_CHUNK` always fits in the 2-byte length.
        let length = (plain.len() as u16).to_be_bytes();
        sealer.seal(&length, &mut self.out)?;
        sealer.seal(plain, &mut self.out)?;
        Ok(())
    }

    fn fail_read(
        &mut self,
        kind: io::ErrorKind,
        msg: &'static str,
        delivered_any: bool,
    ) -> Poll<io::Result<()>> {
        self.opener = None;
        self.read_err = Some((kind, msg));
        if delivered_any {
            Poll::Ready(Ok(()))
        } else {
            Poll::Ready(Err(io::Error::new(kind, msg)))
        }
    }
}

impl<S: AsyncWrite + Unpin> ShadowsocksStream<S> {
    fn poll_drain(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        while self.out_pos < self.out.len() {
            let n = ready!(Pin::new(&mut self.inner).poll_write(cx, &self.out[self.out_pos..]))?;
            if n == 0 {
                return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
            }
            self.out_pos += n;
        }
        self.out.clear();
        self.out_pos = 0;
        Poll::Ready(Ok(()))
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for ShadowsocksStream<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let start_filled = buf.filled().len();
        let mut empty_chunks = 0u8;
        loop {
            if this.plain_pos < this.plain.len() {
                let n = buf.remaining().min(this.plain.len() - this.plain_pos);
                buf.put_slice(&this.plain[this.plain_pos..this.plain_pos + n]);
                this.plain_pos += n;
                if this.plain_pos == this.plain.len() {
                    this.plain.clear();
                    this.plain_pos = 0;
                }
                if buf.remaining() == 0 {
                    return Poll::Ready(Ok(()));
                }
            }
            if buf.remaining() == 0 {
                return Poll::Ready(Ok(()));
            }
            if let Some((kind, msg)) = this.read_err {
                return if buf.filled().len() > start_filled {
                    Poll::Ready(Ok(()))
                } else {
                    Poll::Ready(Err(io::Error::new(kind, msg)))
                };
            }
            let need = match this.stage {
                Stage::Salt => this.cipher.key_len(),
                Stage::Length => 2 + TAG_LEN,
                Stage::Payload(n) => n + TAG_LEN,
            };
            while this.rx_len - this.rx_pos < need {
                // Never stall already-decrypted plaintext waiting for a future frame.
                if buf.filled().len() > start_filled {
                    return Poll::Ready(Ok(()));
                }
                if this.rx_pos == this.rx_len {
                    this.rx_pos = 0;
                    this.rx_len = 0;
                }
                if this.rx.is_empty() {
                    this.rx.resize(INITIAL_RX_BUF.max(need), 0);
                } else {
                    let buffered = this.rx_len - this.rx_pos;
                    let missing = need - buffered;
                    let min_tail = missing.max(16 * 1024).min(this.rx.len());
                    if this.rx.len() - this.rx_len < min_tail && this.rx_pos > 0 {
                        this.rx.copy_within(this.rx_pos..this.rx_len, 0);
                        this.rx_len = buffered;
                        this.rx_pos = 0;
                    }
                    if this.rx.len() < MAX_RX_BUF && this.rx.len() - this.rx_len < missing.max(4096)
                    {
                        this.rx.resize(MAX_RX_BUF.max(this.rx_len + missing), 0);
                    }
                }
                let avail = this.rx.len() - this.rx_len;
                let mut read = ReadBuf::new(&mut this.rx[this.rx_len..]);
                ready!(Pin::new(&mut this.inner).poll_read(cx, &mut read))?;
                let got = read.filled().len();
                if got == 0 {
                    let boundary = this.rx_pos == this.rx_len
                        && matches!(this.stage, Stage::Salt | Stage::Length);
                    return if boundary {
                        Poll::Ready(Ok(()))
                    } else {
                        this.fail_read(
                            io::ErrorKind::UnexpectedEof,
                            "Shadowsocks stream truncated mid-frame",
                            buf.filled().len() > start_filled,
                        )
                    };
                }
                this.rx_len += got;
                if got == avail && this.rx.len() < MAX_RX_BUF {
                    this.rx.resize(MAX_RX_BUF, 0);
                }
            }
            let delivered_any = buf.filled().len() > start_filled;
            match this.stage {
                Stage::Salt => {
                    let key = subkey(&this.key, &this.rx[this.rx_pos..this.rx_pos + need]);
                    this.opener = Some(Opener::new(this.cipher, &key));
                    this.rx_pos += need;
                    this.stage = Stage::Length;
                }
                Stage::Length => {
                    let Some(opener) = this.opener.as_mut() else {
                        return this.fail_read(
                            io::ErrorKind::InvalidData,
                            "Shadowsocks authentication failed (wrong password or cipher?)",
                            delivered_any,
                        );
                    };
                    let Ok(plain) = opener.open(&mut this.rx[this.rx_pos..this.rx_pos + need])
                    else {
                        return this.fail_read(
                            io::ErrorKind::InvalidData,
                            "Shadowsocks authentication failed (wrong password or cipher?)",
                            delivered_any,
                        );
                    };
                    let len = usize::from(u16::from_be_bytes([plain[0], plain[1]]));
                    if len > MAX_CHUNK {
                        return this.fail_read(
                            io::ErrorKind::InvalidData,
                            "Shadowsocks chunk too large",
                            delivered_any,
                        );
                    }
                    this.rx_pos += need;
                    this.stage = Stage::Payload(len);
                }
                Stage::Payload(len) => {
                    let Some(opener) = this.opener.as_mut() else {
                        return this.fail_read(
                            io::ErrorKind::InvalidData,
                            "Shadowsocks authentication failed (wrong password or cipher?)",
                            delivered_any,
                        );
                    };
                    let Ok(dec) = opener.open(&mut this.rx[this.rx_pos..this.rx_pos + need]) else {
                        return this.fail_read(
                            io::ErrorKind::InvalidData,
                            "Shadowsocks authentication failed (wrong password or cipher?)",
                            delivered_any,
                        );
                    };
                    let dec_len = dec.len();
                    debug_assert_eq!(dec_len, len);
                    let plain_slice = &this.rx[this.rx_pos..this.rx_pos + dec_len];
                    let copy_n = buf.remaining().min(dec_len);
                    buf.put_slice(&plain_slice[..copy_n]);
                    if copy_n < dec_len {
                        this.plain.extend_from_slice(&plain_slice[copy_n..]);
                    }
                    this.rx_pos += need;
                    this.stage = Stage::Length;
                    if dec_len == 0 {
                        empty_chunks = empty_chunks.saturating_add(1);
                        if empty_chunks >= 8 {
                            // Bytes already copied out would be lost with `Pending`.
                            if buf.filled().len() > start_filled {
                                return Poll::Ready(Ok(()));
                            }
                            cx.waker().wake_by_ref();
                            return Poll::Pending;
                        }
                    } else {
                        empty_chunks = 0;
                    }
                }
            }
        }
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for ShadowsocksStream<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        // Back-pressure: do not accept more until the previous batch left.
        ready!(this.poll_drain(cx))?;
        if buf.is_empty() {
            return Poll::Ready(Ok(0));
        }
        let take_len = buf.len().min(MAX_WRITE_BATCH);
        let frames = take_len.div_ceil(MAX_CHUNK);
        let needed_cap = 32 + take_len + frames * (2 + TAG_LEN * 2);
        if this.out.capacity() < needed_cap {
            this.out.reserve(needed_cap - this.out.len());
        }
        for chunk in buf[..take_len].chunks(MAX_CHUNK) {
            if let Err(err) = this.seal_chunk(chunk) {
                return Poll::Ready(Err(err));
            }
        }
        // The bytes are accepted; a Pending drain is finished by the next call.
        if let Poll::Ready(Err(err)) = this.poll_drain(cx) {
            return Poll::Ready(Err(err));
        }
        Poll::Ready(Ok(take_len))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.poll_drain(cx))?;
        Pin::new(&mut this.inner).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.poll_drain(cx))?;
        Pin::new(&mut this.inner).poll_shutdown(cx)
    }
}

/// Wrap `io` for a Shadowsocks server and send the target address, so the
/// returned stream is a tunnel to `host:port` (resolved by the server).
pub async fn connect(
    io: Box<dyn Io>,
    cipher: ShadowsocksCipher,
    password: &str,
    host: &str,
    port: u16,
) -> Result<Box<dyn Io>> {
    let header = encode_address(host, port)?;
    let mut stream = ShadowsocksStream::new(io, cipher, password);
    stream.write_all(&header).await?;
    stream.flush().await?;
    Ok(Box::new(stream))
}

/// Seal one UDP datagram for the server: `salt || AEAD(address || payload)`.
pub fn seal_packet(
    cipher: ShadowsocksCipher,
    master: &[u8],
    address: &[u8],
    payload: &[u8],
) -> Vec<u8> {
    let salt_len = cipher.key_len();
    let mut packet = Vec::with_capacity(salt_len + address.len() + payload.len() + TAG_LEN);
    packet.extend_from_slice(&random_salt(salt_len));
    let key = subkey(master, &packet[..salt_len]);
    packet.extend_from_slice(address);
    packet.extend_from_slice(payload);
    let zero_nonce = StreamNonce(0)
        .next()
        .expect("initial UDP packet nonce is within 96-bit limit");
    let tag = key_for(cipher, &key)
        .seal_in_place_separate_tag(zero_nonce, Aad::empty(), &mut packet[salt_len..])
        .expect("sealing a UDP datagram cannot fail");
    packet.extend_from_slice(tag.as_ref());
    packet
}

/// Open one UDP datagram: the sender address header and the payload.
pub fn open_packet(
    cipher: ShadowsocksCipher,
    master: &[u8],
    packet: &[u8],
) -> Option<((String, u16), Vec<u8>)> {
    let salt_len = cipher.key_len();
    if packet.len() < salt_len + TAG_LEN {
        return None;
    }
    let (salt, sealed) = packet.split_at(salt_len);
    let mut data = sealed.to_vec();
    let plain = Opener::new(cipher, &subkey(master, salt))
        .open(&mut data)
        .ok()?;
    let (address, used) = decode_address(plain)?;
    Some((address, plain[used..].to_vec()))
}

/// Reusable Shadowsocks AEAD UDP context derived from a node's cipher and key.
pub struct UdpSession {
    cipher: ShadowsocksCipher,
    master: Vec<u8>,
}

impl std::fmt::Debug for UdpSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UdpSession")
            .field("cipher", &self.cipher)
            .finish_non_exhaustive()
    }
}

impl UdpSession {
    /// Build a UDP session for a Shadowsocks node with a valid cipher and key.
    pub fn from_node(node: &proxyfilter_core::ProxyNode) -> Result<Self> {
        let (Some(cipher), Some(password)) = (node.cipher, node.password.as_deref()) else {
            anyhow::bail!("Shadowsocks node needs a cipher and password");
        };
        Ok(Self {
            cipher,
            master: master_key(password, cipher.key_len()),
        })
    }

    /// Seal one UDP payload addressed to `host:port`.
    pub fn seal(&self, host: &str, port: u16, payload: &[u8]) -> Result<Vec<u8>> {
        let addr = encode_address(host, port)?;
        let total_len = self
            .cipher
            .key_len()
            .saturating_add(addr.len())
            .saturating_add(payload.len())
            .saturating_add(TAG_LEN);
        ensure!(
            total_len <= MAX_UDP_PACKET,
            "Shadowsocks UDP 数据包超出最大长度 ({total_len} > {MAX_UDP_PACKET})"
        );
        Ok(seal_packet(self.cipher, &self.master, &addr, payload))
    }

    /// Decrypt and parse one UDP datagram from the server.
    pub fn open(&self, packet: &[u8]) -> Option<((String, u16), Vec<u8>)> {
        open_packet(self.cipher, &self.master, packet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_nonce_never_wraps_96_bit_counter_back_to_zero() {
        let mut nonce = StreamNonce((1u128 << 96) - 1);
        // The last valid 96-bit nonce (all 0xFF bytes) is usable once.
        let last = nonce
            .next()
            .expect("2^96 - 1 is the final valid 12-byte nonce");
        assert_eq!(last.as_ref(), &[0xffu8; 12]);
        // Once exhausted at 2^96, `next()` must fail closed instead of wrapping to all-zeros.
        assert!(nonce.next().is_err());
        assert!(nonce.next().is_err());
    }

    #[test]
    fn encode_address_strips_brackets_and_canonicalizes_ipv4_mapped() {
        assert_eq!(
            encode_address("::ffff:198.51.100.5", 53).unwrap(),
            [1, 198, 51, 100, 5, 0, 53]
        );
        assert_eq!(
            encode_address("[::ffff:198.51.100.5]", 53).unwrap(),
            [1, 198, 51, 100, 5, 0, 53]
        );
        let v6: Ipv6Addr = "2001:db8::9".parse().unwrap();
        let encoded = encode_address("[2001:db8::9]", 443).unwrap();
        assert_eq!(encoded[0], 4);
        assert_eq!(&encoded[1..17], &v6.octets());
        assert_eq!(&encoded[17..19], &443u16.to_be_bytes());
        assert!(encode_address("", 53).is_err());
        assert!(encode_address("[]", 53).is_err());
    }

    #[test]
    fn decode_address_normalizes_mapped_v6_domains_and_rejects_zero_port() {
        let mapped = Ipv4Addr::new(198, 51, 100, 5).to_ipv6_mapped();
        let mut raw_mapped = vec![4];
        raw_mapped.extend_from_slice(&mapped.octets());
        raw_mapped.extend_from_slice(&19132u16.to_be_bytes());
        assert_eq!(
            decode_address(&raw_mapped),
            Some((("198.51.100.5".to_owned(), 19132), 19))
        );

        let v6: Ipv6Addr = "2001:db8::1".parse().unwrap();
        let mut raw_v6 = vec![4];
        raw_v6.extend_from_slice(&v6.octets());
        raw_v6.extend_from_slice(&443u16.to_be_bytes());
        assert_eq!(
            decode_address(&raw_v6),
            Some((("2001:db8::1".to_owned(), 443), 19))
        );

        let mut domain = vec![3, 12];
        domain.extend_from_slice(b"Example.COM.");
        domain.extend_from_slice(&53u16.to_be_bytes());
        assert_eq!(
            decode_address(&domain),
            Some((("example.com".to_owned(), 53), 16))
        );

        let mut dots = vec![3, 3];
        dots.extend_from_slice(b"...");
        dots.extend_from_slice(&53u16.to_be_bytes());
        assert_eq!(decode_address(&dots), None);

        let zero_port = [1, 198, 51, 100, 5, 0, 0];
        assert_eq!(decode_address(&zero_port), None);
    }

    #[test]
    fn udp_session_opens_mapped_v6_reply_and_caps_total_packet_size() {
        // Made at run time: a key written into the source reads as a real one.
        let secret = std::process::id().to_string().repeat(8);
        let cipher = ShadowsocksCipher::Chacha20IetfPoly1305;
        let master = master_key(&secret, cipher.key_len());
        let session = UdpSession {
            cipher,
            master: master.clone(),
        };

        let mapped = Ipv4Addr::new(198, 51, 100, 5).to_ipv6_mapped();
        let mut raw_addr = vec![4];
        raw_addr.extend_from_slice(&mapped.octets());
        raw_addr.extend_from_slice(&19132u16.to_be_bytes());
        let sealed = seal_packet(cipher, &master, &raw_addr, b"raknet-pong");
        let ((host, port), payload) = session.open(&sealed).unwrap();
        assert_eq!((host.as_str(), port), ("198.51.100.5", 19132));
        assert_eq!(payload, b"raknet-pong");

        let addr_len = encode_address("198.51.100.5", 19132).unwrap().len();
        let max_payload = MAX_UDP_PACKET - cipher.key_len() - addr_len - TAG_LEN;
        let ok = session
            .seal("198.51.100.5", 19132, &vec![0x42; max_payload])
            .unwrap();
        assert_eq!(ok.len(), MAX_UDP_PACKET);

        let err = session
            .seal("198.51.100.5", 19132, &vec![0x42; max_payload + 1])
            .unwrap_err();
        let msg = format!("{err:#}");
        assert!(msg.contains("65507"), "unexpected error: {msg}");
        assert!(!msg.contains(&secret));
    }
}
