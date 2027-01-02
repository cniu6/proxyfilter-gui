//! IKEv1 with a pre-shared key (RFC 2409): Main Mode, then Quick Mode for one
//! ESP association in UDP-encapsulated transport mode (RFC 3947, RFC 3948).
//! NAT traversal is always chosen, so that ESP travels in UDP whatever is on
//! the path.

use super::crypto::{random, Cipher, DhSecret, Hash};
use super::esp::{Direction, EspSa, CLIENT_PORT};
use super::MARKER;
use anyhow::{bail, ensure, Context, Result};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::Duration;
use tokio::net::UdpSocket;

const HEADER: usize = 28;
const VERSION: u8 = 0x10;
const MAIN_MODE: u8 = 2;
const INFORMATIONAL: u8 = 5;
const QUICK_MODE: u8 = 32;
const ENCRYPTED: u8 = 1;
const NAT_PORT: u16 = 4500;

// Payload types.
const SA: u8 = 1;
const PROPOSAL: u8 = 2;
const TRANSFORM: u8 = 3;
const KE: u8 = 4;
const ID: u8 = 5;
const HASH: u8 = 8;
const NONCE: u8 = 10;
const NOTIFY: u8 = 11;
const DELETE: u8 = 12;
const VENDOR: u8 = 13;
const NAT_D: u8 = 20;
const NAT_OA: u8 = 21;

/// "RFC 3947" hashed with MD5.
const NAT_T_VENDOR: [u8; 16] = [
    0x4a, 0x13, 0x1c, 0x81, 0x07, 0x03, 0x58, 0x45, 0x5c, 0x57, 0x28, 0xf2, 0x0e, 0x95, 0x45, 0x2f,
];

const PHASE1_SECONDS: u16 = 28_800;
const PHASE2_SECONDS: u16 = 28_800;
/// How long each try of a message waits for its answer.
const WAITS: [Duration; 4] = [
    Duration::from_secs(2),
    Duration::from_secs(3),
    Duration::from_secs(4),
    Duration::from_secs(6),
];

/// What is kept of IKE once the ESP association exists: enough to hear the
/// server end it and to say goodbye.
pub(in crate::vpn) struct IkeSa {
    cookies: [u8; 16],
    cipher: Cipher,
    hash: Hash,
    key: Vec<u8>,
    skeyid_a: Vec<u8>,
    /// The last cipher block of phase 1, from which later IVs come.
    last_block: Vec<u8>,
}

pub(in crate::vpn) struct Established {
    pub ike: IkeSa,
    pub esp: EspSa,
    /// Where the server takes both ESP and IKE from now on.
    pub server: SocketAddr,
}

struct Payload<'a> {
    kind: u8,
    body: &'a [u8],
    /// With its generic header.
    whole: &'a [u8],
}

fn payloads(mut kind: u8, mut data: &[u8]) -> Result<Vec<Payload<'_>>> {
    let mut out = Vec::new();
    while kind != 0 {
        ensure!(data.len() >= 4, "IPsec payload is cut short");
        let len = usize::from(u16::from_be_bytes([data[2], data[3]]));
        ensure!(len >= 4 && len <= data.len(), "IPsec payload length");
        out.push(Payload {
            kind,
            body: &data[4..len],
            whole: &data[..len],
        });
        kind = data[0];
        data = &data[len..];
        ensure!(out.len() <= 32, "too many IPsec payloads");
    }
    Ok(out)
}

fn find<'a>(payloads: &'a [Payload<'_>], kind: u8) -> Result<&'a [u8]> {
    payloads
        .iter()
        .find(|p| p.kind == kind)
        .map(|p| p.body)
        .with_context(|| format!("IPsec answer lacks payload {kind}"))
}

/// Chain `(type, body)` pairs; returns the first type and the bytes.
fn chain(items: &[(u8, Vec<u8>)]) -> (u8, Vec<u8>) {
    let mut out = Vec::new();
    for (i, (_, body)) in items.iter().enumerate() {
        out.push(items.get(i + 1).map_or(0, |next| next.0));
        out.push(0);
        out.extend_from_slice(&(body.len() as u16 + 4).to_be_bytes());
        out.extend_from_slice(body);
    }
    (items.first().map_or(0, |first| first.0), out)
}

fn message(
    cookies: &[u8; 16],
    first: u8,
    exchange: u8,
    flags: u8,
    id: u32,
    body: &[u8],
) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER + body.len());
    out.extend_from_slice(cookies);
    out.extend_from_slice(&[first, VERSION, exchange, flags]);
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(&((HEADER + body.len()) as u32).to_be_bytes());
    out.extend_from_slice(body);
    out
}

struct Header<'a> {
    cookies: &'a [u8],
    first: u8,
    exchange: u8,
    flags: u8,
    id: u32,
    body: &'a [u8],
}

fn header(data: &[u8]) -> Option<Header<'_>> {
    if data.len() < HEADER {
        return None;
    }
    let length = u32::from_be_bytes(data[24..28].try_into().ok()?) as usize;
    if length < HEADER || length > data.len() {
        return None;
    }
    Some(Header {
        cookies: &data[..16],
        first: data[16],
        exchange: data[18],
        flags: data[19],
        id: u32::from_be_bytes(data[20..24].try_into().ok()?),
        body: &data[HEADER..length],
    })
}

fn attribute(out: &mut Vec<u8>, kind: u16, value: u16) {
    out.extend_from_slice(&(0x8000 | kind).to_be_bytes());
    out.extend_from_slice(&value.to_be_bytes());
}

/// The attributes of a transform as `(type, value)`, short and long alike.
fn attributes(mut data: &[u8]) -> Vec<(u16, u32)> {
    let mut out = Vec::new();
    while data.len() >= 4 {
        let kind = u16::from_be_bytes([data[0], data[1]]);
        let value = u16::from_be_bytes([data[2], data[3]]);
        if kind & 0x8000 != 0 {
            out.push((kind & 0x7fff, u32::from(value)));
            data = &data[4..];
        } else {
            let end = 4 + usize::from(value);
            let Some(long) = data.get(4..end) else {
                break;
            };
            if long.len() > 4 {
                data = &data[end..];
                continue;
            }
            let number = long.iter().fold(0u32, |n, &b| (n << 8) | u32::from(b));
            out.push((kind, number));
            data = &data[end..];
        }
    }
    out
}

/// One SA payload body holding one proposal with `transforms`.
fn sa_body(protocol: u8, spi: &[u8], transforms: &[(u8, Vec<u8>)]) -> Vec<u8> {
    let items: Vec<(u8, Vec<u8>)> = transforms
        .iter()
        .enumerate()
        .map(|(i, (id, attributes))| {
            let mut body = vec![i as u8 + 1, *id, 0, 0];
            body.extend_from_slice(attributes);
            (TRANSFORM, body)
        })
        .collect();
    let (_, transforms_bytes) = chain(&items);
    let mut proposal = vec![1, protocol, spi.len() as u8, transforms.len() as u8];
    proposal.extend_from_slice(spi);
    proposal.extend_from_slice(&transforms_bytes);
    // DOI IPsec, situation "identity only".
    let mut out = vec![0, 0, 0, 1, 0, 0, 0, 1];
    out.extend(chain(&[(PROPOSAL, proposal)]).1);
    out
}

/// What the server picked from an offer.
struct Chosen {
    spi: Vec<u8>,
    transform: u8,
    attributes: Vec<(u16, u32)>,
}

/// The SPI and the one transform the server chose.
fn chosen(sa: &[u8]) -> Result<Chosen> {
    ensure!(sa.len() > 8, "IPsec SA is cut short");
    let proposals = payloads(PROPOSAL, &sa[8..])?;
    let proposal = proposals.first().context("IPsec SA has no proposal")?.body;
    ensure!(proposal.len() >= 4, "IPsec proposal is cut short");
    let spi_len = usize::from(proposal[2]);
    let spi = proposal.get(4..4 + spi_len).context("IPsec SPI")?.to_vec();
    let transforms = payloads(TRANSFORM, &proposal[4 + spi_len..])?;
    let transform = transforms
        .first()
        .context("IPsec SA has no transform")?
        .body;
    ensure!(transform.len() >= 4, "IPsec transform is cut short");
    Ok(Chosen {
        spi,
        transform: transform[1],
        attributes: attributes(&transform[4..]),
    })
}

fn value(attributes: &[(u16, u32)], kind: u16) -> Option<u32> {
    attributes.iter().find(|a| a.0 == kind).map(|a| a.1)
}

fn phase1_transforms() -> Vec<(u8, Vec<u8>)> {
    // Always AES-CBC (7): key length, hash (2 SHA-1, 4 SHA-256) and group,
    // best first.
    [
        (256, 4, 14),
        (256, 2, 14),
        (128, 2, 14),
        (256, 2, 2),
        (128, 2, 2),
    ]
    .into_iter()
    .map(|(bits, hash, group)| {
        let mut out = Vec::new();
        attribute(&mut out, 1, 7);
        attribute(&mut out, 14, bits);
        attribute(&mut out, 2, hash);
        attribute(&mut out, 3, 1); // pre-shared key
        attribute(&mut out, 4, group);
        attribute(&mut out, 11, 1); // lifetime in seconds
        attribute(&mut out, 12, PHASE1_SECONDS);
        (1, out) // KEY_IKE
    })
    .collect()
}

fn phase2_transforms() -> Vec<(u8, Vec<u8>)> {
    // Always ESP AES-CBC (12): key length and check (5 HMAC-SHA-256, 2 HMAC-SHA1).
    [(256, 5), (256, 2), (128, 2)]
        .into_iter()
        .map(|(bits, check)| {
            let mut out = Vec::new();
            attribute(&mut out, 1, 1); // lifetime in seconds
            attribute(&mut out, 2, PHASE2_SECONDS);
            attribute(&mut out, 4, 4); // UDP-encapsulated transport
            attribute(&mut out, 5, check);
            attribute(&mut out, 6, bits);
            (12, out)
        })
        .collect()
}

fn cipher_of(bits: Option<u32>) -> Result<Cipher> {
    Ok(match bits {
        Some(128) | None => Cipher::Aes128,
        Some(256) => Cipher::Aes256,
        Some(bits) => bail!("IPsec AES-{bits} is not supported"),
    })
}

/// A key of `len` bytes from `base` (RFC 2409 appendix B).
fn stretch(hash: Hash, base: &[u8], len: usize) -> Vec<u8> {
    if base.len() >= len {
        return base[..len].to_vec();
    }
    let mut out = Vec::new();
    let mut block = vec![0];
    while out.len() < len {
        block = hash.hmac(base, &[&block]);
        out.extend_from_slice(&block);
    }
    out.truncate(len);
    out
}

impl IkeSa {
    fn iv(&self, id: u32) -> Vec<u8> {
        let mut iv = self.hash.digest(&[&self.last_block, &id.to_be_bytes()]);
        iv.truncate(self.cipher.block_len());
        iv
    }

    /// Pad and encrypt `body` into a whole message; also the next IV.
    fn seal(
        &self,
        first: u8,
        exchange: u8,
        id: u32,
        iv: &[u8],
        mut body: Vec<u8>,
    ) -> Result<(Vec<u8>, Vec<u8>)> {
        let block = self.cipher.block_len();
        body.resize(body.len().div_ceil(block) * block, 0);
        self.cipher.encrypt(&self.key, iv, &mut body)?;
        let next = body[body.len() - block..].to_vec();
        Ok((
            message(&self.cookies, first, exchange, ENCRYPTED, id, &body),
            next,
        ))
    }

    /// The plain payloads of an encrypted message and the IV after it.
    fn open(&self, body: &[u8], iv: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
        let block = self.cipher.block_len();
        let mut plain = body.to_vec();
        self.cipher.decrypt(&self.key, iv, &mut plain)?;
        Ok((plain, body[body.len() - block..].to_vec()))
    }

    /// The messages that end the ESP association and this one.
    pub(in crate::vpn) fn goodbyes(&self, inbound_spi: u32) -> Vec<Vec<u8>> {
        let esp = (3u8, inbound_spi.to_be_bytes().to_vec());
        let ike = (1u8, self.cookies.to_vec());
        [esp, ike]
            .into_iter()
            .filter_map(|(protocol, spi)| {
                let mut delete = vec![0, 0, 0, 1, protocol, spi.len() as u8, 0, 1];
                delete.extend(spi);
                let id = u32::from_be_bytes(random(4).ok()?.try_into().ok()?).max(1);
                let (_, after) = chain(&[(DELETE, delete.clone())]);
                let check = self.hash.hmac(&self.skeyid_a, &[&id.to_be_bytes(), &after]);
                let (first, body) = chain(&[(HASH, check), (DELETE, delete)]);
                let (packet, _) = self
                    .seal(first, INFORMATIONAL, id, &self.iv(id), body)
                    .ok()?;
                Some([&MARKER[..], &packet].concat())
            })
            .collect()
    }

    /// Whether `packet` (without its marker) is the server ending the tunnel.
    pub(in crate::vpn) fn is_goodbye(&self, packet: &[u8]) -> bool {
        let Some(head) = header(packet) else {
            return false;
        };
        if head.cookies != self.cookies
            || head.exchange != INFORMATIONAL
            || head.flags & ENCRYPTED == 0
        {
            return false;
        }
        let Ok((plain, _)) = self.open(head.body, &self.iv(head.id)) else {
            return false;
        };
        let Ok(found) = payloads(head.first, &plain) else {
            return false;
        };
        // Authenticated before it is believed.
        let Some((check, rest)) = found.split_first().filter(|(h, _)| h.kind == HASH) else {
            return false;
        };
        let after: Vec<u8> = rest.iter().flat_map(|p| p.whole.to_vec()).collect();
        let expected = self
            .hash
            .hmac(&self.skeyid_a, &[&head.id.to_be_bytes(), &after]);
        constant_time_eq(check.body, &expected) && rest.iter().any(|p| p.kind == DELETE)
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |diff, (x, y)| diff | (x ^ y)) == 0
}

/// An error notification sent in the clear, in words.
fn refusal(head: &Header<'_>) -> Option<&'static str> {
    if head.exchange != INFORMATIONAL || head.flags & ENCRYPTED != 0 {
        return None;
    }
    let found = payloads(head.first, head.body).ok()?;
    let notify = found.iter().find(|p| p.kind == NOTIFY)?.body;
    let kind = u16::from_be_bytes([*notify.get(6)?, *notify.get(7)?]);
    Some(match kind {
        14 => "服务器不接受任何一种加密组合",
        16..=18 | 23 | 24 => "服务器拒绝了身份验证，请检查预共享密钥",
        // Status notifications are not refusals.
        16_384.. => return None,
        _ => "服务器返回了错误",
    })
}

struct Wire<'a> {
    socket: &'a UdpSocket,
    server: SocketAddr,
    /// IKE messages carry a marker once on the NAT port.
    marked: bool,
}

impl Wire<'_> {
    async fn send(&self, packet: &[u8]) -> Result<()> {
        if self.marked {
            let marked = [&MARKER[..], packet].concat();
            self.socket.send_to(&marked, self.server).await?;
        } else {
            self.socket.send_to(packet, self.server).await?;
        }
        Ok(())
    }

    /// Send `packet` until `wanted` answers it.
    async fn exchange(
        &self,
        packet: &[u8],
        cookies: &[u8],
        wanted: impl Fn(&Header<'_>) -> bool,
        silence: &'static str,
    ) -> Result<Vec<u8>> {
        let mut buf = vec![0; 8192];
        for wait in WAITS {
            self.send(packet).await?;
            let deadline = tokio::time::Instant::now() + wait;
            while let Ok(received) =
                tokio::time::timeout_at(deadline, self.socket.recv_from(&mut buf)).await
            {
                let (n, from) = received?;
                if from.ip().to_canonical() != self.server.ip().to_canonical()
                    || from.port() != self.server.port()
                {
                    continue;
                }
                let mut data = &buf[..n];
                if self.marked {
                    let Some(rest) = data.strip_prefix(&MARKER) else {
                        continue;
                    };
                    data = rest;
                }
                let Some(head) = header(data) else {
                    continue;
                };
                if head.cookies.starts_with(cookies) {
                    if let Some(why) = refusal(&head) {
                        bail!("IPsec：{why}");
                    }
                }
                if wanted(&head) {
                    return Ok(data.to_vec());
                }
            }
        }
        bail!(silence)
    }
}

/// Our address on the way to `server`, which identifies us to it.
fn local_address(server: Ipv4Addr) -> Ipv4Addr {
    let ask = || -> std::io::Result<SocketAddr> {
        let probe = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
        probe.connect((server, 500))?;
        probe.local_addr()
    };
    match ask() {
        Ok(SocketAddr::V4(local)) => *local.ip(),
        _ => Ipv4Addr::UNSPECIFIED,
    }
}

fn nat_hash(hash: Hash, cookies: &[u8; 16], address: SocketAddrV4) -> Vec<u8> {
    hash.digest(&[
        cookies,
        &address.ip().octets(),
        &address.port().to_be_bytes(),
    ])
}

/// Negotiate with the server at `ike` (normally its port 500) for the L2TP
/// datagrams to `l2tp_port`.
pub(in crate::vpn) async fn establish(
    socket: &UdpSocket,
    ike: SocketAddr,
    l2tp_port: u16,
    psk: &str,
) -> Result<Established> {
    let SocketAddr::V4(server) = ike else {
        bail!("L2TP/IPsec 只支持 IPv4 服务器地址");
    };
    let mut wire = Wire {
        socket,
        server: ike,
        marked: false,
    };
    let local = local_address(*server.ip());

    // Messages 1 and 2: the proposal and the server's choice.
    let mut cookies = [0; 16];
    cookies[..8].copy_from_slice(&random(8)?);
    let offer = sa_body(1, &[], &phase1_transforms());
    let (first, body) = chain(&[(SA, offer.clone()), (VENDOR, NAT_T_VENDOR.to_vec())]);
    let ours: [u8; 8] = cookies[..8].try_into()?;
    let answer = wire
        .exchange(
            &message(&cookies, first, MAIN_MODE, 0, 0, &body),
            &ours,
            |h| h.cookies[..8] == ours && h.exchange == MAIN_MODE,
            "IPsec 服务器没有回应（UDP 500）",
        )
        .await?;
    let head = header(&answer).context("IPsec answer")?;
    cookies.copy_from_slice(head.cookies);
    let found = payloads(head.first, head.body)?;
    let picked = chosen(find(&found, SA)?)?.attributes;
    ensure!(
        found
            .iter()
            .any(|p| p.kind == VENDOR && p.body == NAT_T_VENDOR),
        "IPsec 服务器不支持 NAT 穿越（RFC 3947）"
    );
    let cipher = match value(&picked, 1) {
        Some(7) => cipher_of(value(&picked, 14))?,
        _ => bail!("IPsec 服务器选了不支持的加密"),
    };
    let hash = match value(&picked, 2) {
        Some(2) => Hash::Sha1,
        Some(4) => Hash::Sha256,
        _ => bail!("IPsec 服务器选了不支持的校验"),
    };
    let group = value(&picked, 4).context("IPsec group")? as u16;

    // Messages 3 and 4: keys and nonces. Our own address is given as nowhere,
    // so that the server takes us to be behind NAT.
    let dh = DhSecret::new(group)?;
    let mine = dh.public();
    let nonce = random(32)?;
    let nowhere = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0);
    let (first, body) = chain(&[
        (KE, mine.clone()),
        (NONCE, nonce.clone()),
        (NAT_D, nat_hash(hash, &cookies, server)),
        (NAT_D, nat_hash(hash, &cookies, nowhere)),
    ]);
    let answer = wire
        .exchange(
            &message(&cookies, first, MAIN_MODE, 0, 0, &body),
            &cookies,
            |h| h.cookies == cookies && h.exchange == MAIN_MODE && h.first == KE,
            "IPsec 密钥交换超时",
        )
        .await?;
    let head = header(&answer).context("IPsec answer")?;
    let found = payloads(head.first, head.body)?;
    let theirs = find(&found, KE)?.to_vec();
    let their_nonce = find(&found, NONCE)?.to_vec();
    let shared = dh.shared(&theirs)?;

    let skeyid = hash.hmac(psk.as_bytes(), &[&nonce, &their_nonce]);
    let skeyid_d = hash.hmac(&skeyid, &[&shared, &cookies, &[0]]);
    let skeyid_a = hash.hmac(&skeyid, &[&skeyid_d, &shared, &cookies, &[1]]);
    let skeyid_e = hash.hmac(&skeyid, &[&skeyid_a, &shared, &cookies, &[2]]);
    let mut iv = hash.digest(&[&mine, &theirs]);
    iv.truncate(cipher.block_len());
    let mut sa = IkeSa {
        cookies,
        cipher,
        hash,
        key: stretch(hash, &skeyid_e, cipher.key_len()),
        skeyid_a,
        last_block: Vec::new(),
    };

    // Messages 5 and 6, on the NAT port: who we are, proved with the key.
    wire.server = SocketAddr::new(ike.ip(), NAT_PORT);
    wire.marked = true;
    let mut identity = vec![1, 0, 0, 0];
    identity.extend_from_slice(&local.octets());
    let offered = &offer;
    let proof = hash.hmac(
        &skeyid,
        &[
            &mine,
            &theirs,
            &cookies[..8],
            &cookies[8..],
            offered,
            &identity,
        ],
    );
    let (first, body) = chain(&[(ID, identity), (HASH, proof)]);
    let (packet, iv) = sa.seal(first, MAIN_MODE, 0, &iv, body)?;
    let answer = wire
        .exchange(
            &packet,
            &cookies,
            |h| h.cookies == cookies && h.exchange == MAIN_MODE && h.flags & ENCRYPTED != 0,
            "IPsec 身份验证没有回应，请检查预共享密钥",
        )
        .await?;
    let head = header(&answer).context("IPsec answer")?;
    let wrong_key = "IPsec 身份验证失败，请检查预共享密钥";
    let (plain, last_block) = sa.open(head.body, &iv).context(wrong_key)?;
    let found = payloads(head.first, &plain).context(wrong_key)?;
    let their_identity = find(&found, ID).context(wrong_key)?;
    let expected = hash.hmac(
        &skeyid,
        &[
            &theirs,
            &mine,
            &cookies[8..],
            &cookies[..8],
            offered,
            their_identity,
        ],
    );
    ensure!(constant_time_eq(find(&found, HASH)?, &expected), wrong_key);
    sa.last_block = last_block;

    // Quick Mode: the ESP association.
    let id = u32::from_be_bytes(random(4)?.as_slice().try_into()?).max(1);
    let inbound_spi = u32::from_be_bytes(random(4)?.as_slice().try_into()?) | 0x0001_0000;
    let my_nonce = random(32)?;
    let selector = |address: Ipv4Addr, port: u16| {
        let mut out = vec![1, 17];
        out.extend_from_slice(&port.to_be_bytes());
        out.extend_from_slice(&address.octets());
        out
    };
    let original = |address: Ipv4Addr| {
        let mut out = vec![1, 0, 0, 0];
        out.extend_from_slice(&address.octets());
        out
    };
    let items = [
        (
            SA,
            sa_body(3, &inbound_spi.to_be_bytes(), &phase2_transforms()),
        ),
        (NONCE, my_nonce.clone()),
        (ID, selector(local, CLIENT_PORT)),
        (ID, selector(*server.ip(), l2tp_port)),
        (NAT_OA, original(local)),
        (NAT_OA, original(*server.ip())),
    ];
    let (_, after) = chain(&items);
    let check = hash.hmac(&sa.skeyid_a, &[&id.to_be_bytes(), &after]);
    let mut with_hash = vec![(HASH, check)];
    with_hash.extend(items);
    let (first, body) = chain(&with_hash);
    let (packet, iv) = sa.seal(first, QUICK_MODE, id, &sa.iv(id), body)?;
    let answer = wire
        .exchange(
            &packet,
            &cookies,
            |h| {
                h.cookies == cookies
                    && h.exchange == QUICK_MODE
                    && h.id == id
                    && h.flags & ENCRYPTED != 0
            },
            "IPsec 隧道协商没有回应",
        )
        .await?;
    let head = header(&answer).context("IPsec answer")?;
    let (plain, iv) = sa.open(head.body, &iv)?;
    let found = payloads(head.first, &plain)?;
    let (their_check, rest) = found
        .split_first()
        .filter(|(h, _)| h.kind == HASH)
        .context("IPsec Quick Mode lacks its hash")?;
    let after: Vec<u8> = rest.iter().flat_map(|p| p.whole.to_vec()).collect();
    let expected = hash.hmac(&sa.skeyid_a, &[&id.to_be_bytes(), &my_nonce, &after]);
    ensure!(
        constant_time_eq(their_check.body, &expected),
        "IPsec Quick Mode hash"
    );
    let Chosen {
        spi,
        transform,
        attributes: picked,
    } = chosen(find(&found, SA)?)?;
    let outbound_spi = u32::from_be_bytes(spi.as_slice().try_into().context("IPsec SPI")?);
    let esp_cipher = match transform {
        12 => cipher_of(value(&picked, 6))?,
        _ => bail!("IPsec 服务器选了不支持的 ESP 加密"),
    };
    let esp_hash = match value(&picked, 5) {
        Some(2) => Hash::Sha1,
        Some(5) => Hash::Sha256,
        _ => bail!("IPsec 服务器选了不支持的 ESP 校验"),
    };
    let their_nonce = find(&found, NONCE)?.to_vec();
    let check = hash.hmac(
        &sa.skeyid_a,
        &[&[0], &id.to_be_bytes(), &my_nonce, &their_nonce],
    );
    let (first, body) = chain(&[(HASH, check)]);
    let (packet, _) = sa.seal(first, QUICK_MODE, id, &iv, body)?;
    wire.send(&packet).await?;

    let keys = |spi: u32| -> Direction {
        let spi_bytes = spi.to_be_bytes();
        let need = esp_cipher.key_len() + esp_hash.len();
        let mut material: Vec<u8> = Vec::new();
        let mut block = Vec::new();
        while material.len() < need {
            block = hash.hmac(
                &skeyid_d,
                &[&block, &[3], &spi_bytes, &my_nonce, &their_nonce],
            );
            material.extend_from_slice(&block);
        }
        Direction {
            spi,
            encrypt: material[..esp_cipher.key_len()].to_vec(),
            authenticate: material[esp_cipher.key_len()..need].to_vec(),
        }
    };
    let esp = EspSa::new(
        esp_cipher,
        esp_hash,
        keys(inbound_spi),
        keys(outbound_spi),
        l2tp_port,
    );
    Ok(Established {
        ike: sa,
        esp,
        server: wire.server,
    })
}

/// A short hex form for errors in tests.
#[cfg(test)]
fn describe(data: &[u8]) -> Result<String> {
    let head = header(data).context("no header")?;
    Ok(format!("exchange {} payload {}", head.exchange, head.first))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_chains_round_trip_and_reject_bad_lengths() {
        let (first, bytes) = chain(&[(KE, vec![1, 2, 3]), (NONCE, vec![4])]);
        let found = payloads(first, &bytes).unwrap();
        assert_eq!(find(&found, KE).unwrap(), [1, 2, 3]);
        assert_eq!(find(&found, NONCE).unwrap(), [4]);
        assert!(find(&found, SA).is_err());
        for broken in [&bytes[..3], &bytes[..6], &[NONCE, 0, 0, 2]] {
            assert!(payloads(first, broken).is_err(), "{broken:?}");
        }
        let packet = message(&[7; 16], first, MAIN_MODE, 0, 0, &bytes);
        assert_eq!(describe(&packet).unwrap(), "exchange 2 payload 4");
        assert!(header(&packet[..HEADER - 1]).is_none());
        assert!(header(&packet[..packet.len() - 1]).is_none());
    }

    #[test]
    fn the_offered_transforms_can_be_read_back() {
        let offer = sa_body(3, &[1, 2, 3, 4], &phase2_transforms());
        let Chosen {
            spi,
            transform,
            attributes,
        } = chosen(&offer).unwrap();
        assert_eq!((spi, transform), (vec![1, 2, 3, 4], 12));
        assert_eq!(value(&attributes, 4), Some(4));
        assert_eq!(value(&attributes, 6), Some(256));
    }

    #[test]
    fn a_short_key_is_stretched() {
        assert_eq!(stretch(Hash::Sha1, &[1; 20], 16), [1; 16]);
        assert_eq!(stretch(Hash::Sha1, &[1; 20], 24).len(), 24);
    }
}
