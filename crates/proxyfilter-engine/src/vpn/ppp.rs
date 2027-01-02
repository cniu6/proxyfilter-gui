//! PPP (RFC 1661) as L2TP and PPTP carry it: LCP, whichever of PAP, CHAP or
//! MS-CHAP-V2 the server asks for, CCP and MPPE where the link has to encrypt
//! (PPTP), then IPCP for an address. No I/O here: frames go in, frames to send
//! come out.

use super::{mppe, mschap};
use md5::{Digest, Md5};
use ring::rand::{SecureRandom, SystemRandom};
use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

const IPV4: u16 = 0x0021;
const LCP: u16 = 0xc021;
const PAP: u16 = 0xc023;
const CHAP: u16 = 0xc223;
const IPCP: u16 = 0x8021;
const CCP: u16 = 0x80fd;
const COMPRESSED: u16 = 0x00fd;

const CONF_REQ: u8 = 1;
const CONF_ACK: u8 = 2;
const CONF_NAK: u8 = 3;
const CONF_REJ: u8 = 4;
const TERM_REQ: u8 = 5;
const TERM_ACK: u8 = 6;
const PROTO_REJ: u8 = 8;
const ECHO_REQ: u8 = 9;
const ECHO_REPLY: u8 = 10;
const RESET_REQ: u8 = 14;
const RESET_ACK: u8 = 15;

const OPT_MRU: u8 = 1;
const OPT_ACCM: u8 = 2;
const OPT_AUTH: u8 = 3;
const OPT_MAGIC: u8 = 5;
const OPT_PFC: u8 = 7;
const OPT_ACFC: u8 = 8;
const OPT_MPPE: u8 = 18;
const OPT_IP: u8 = 3;
const OPT_DNS: u8 = 129;
const OPT_DNS2: u8 = 131;

const CHAP_MD5: u8 = 5;
const CHAP_MSV2: u8 = 0x81;

const RETRY: Duration = Duration::from_secs(3);
const MAX_RETRIES: u32 = 8;
const MAX_NAKS: u8 = 5;
const ECHO_EVERY: Duration = Duration::from_secs(20);
const MAX_UNANSWERED: u32 = 4;

/// Why a link ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The server refused the user name or password.
    Refused,
    /// The server accepted but could not prove it knows the password.
    ServerUnproven,
    /// The server stopped answering.
    Silent,
    /// The server ended the link.
    Closed,
    /// The server gave no IPv4 address.
    NoAddress,
    /// The link has to encrypt and the server cannot.
    NoEncryption,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Refused => "VPN 服务器拒绝了用户名或密码",
            Self::ServerUnproven => "VPN 服务器无法证明自己知道密码",
            Self::Silent => "VPN 服务器没有回应",
            Self::Closed => "VPN 服务器断开了连接",
            Self::NoAddress => "VPN 服务器没有分配 IPv4 地址",
            Self::NoEncryption => "VPN 服务器不支持 MPPE-128 加密",
        })
    }
}

/// The address the server gave this end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Lease {
    pub address: Ipv4Addr,
    /// The server's end of the link.
    pub gateway: Ipv4Addr,
    pub dns: Vec<Ipv4Addr>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Auth {
    Pap,
    Md5,
    MsChapV2,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Lcp,
    Auth,
    Encryption,
    Network,
    Open,
    Dead(Failure),
}

pub(crate) struct Ppp {
    user: String,
    password: String,
    mru: u16,
    magic: u32,
    phase: Phase,
    out: Vec<Vec<u8>>,
    next_id: u8,
    /// The request awaiting an answer: protocol, id and the frame.
    pending: Option<(u16, u8, Vec<u8>)>,
    sent: Instant,
    retries: u32,
    // LCP
    send_mru: bool,
    send_magic: bool,
    lcp_naks: u8,
    our_lcp_done: bool,
    their_lcp_done: bool,
    auth: Option<Auth>,
    /// What an MS-CHAP-V2 success has to carry.
    expected: Option<String>,
    // MPPE
    encrypt: bool,
    /// The server was asked once to use MS-CHAP-V2, which MPPE needs.
    auth_nak: bool,
    /// Our MS-CHAP-V2 answer, which the keys come from.
    response: Option<[u8; 24]>,
    /// The MPPE bits we ask to receive with.
    ccp_bits: u32,
    ccp_naks: u8,
    sender: Option<mppe::Sender>,
    receiver: Option<mppe::Receiver>,
    /// The last packet decrypted.
    plain: Vec<u8>,
    // IPCP
    address: Ipv4Addr,
    dns: [Option<Ipv4Addr>; 2],
    gateway: Ipv4Addr,
    our_ip_done: bool,
    their_ip_done: bool,
    ipcp_started: bool,
    ipcp_naks: u8,
    unanswered: u32,
}

fn random<const N: usize>() -> [u8; N] {
    let mut out = [0; N];
    // A failed generator leaves zeroes, which only weakens the magic number.
    let _ = SystemRandom::new().fill(&mut out);
    out
}

fn frame(protocol: u16, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 4);
    out.extend_from_slice(&[0xff, 0x03]);
    out.extend_from_slice(&protocol.to_be_bytes());
    out.extend_from_slice(payload);
    out
}

fn packet(code: u8, id: u8, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 4);
    out.push(code);
    out.push(id);
    out.extend_from_slice(&((data.len() + 4) as u16).to_be_bytes());
    out.extend_from_slice(data);
    out
}

fn option(out: &mut Vec<u8>, kind: u8, value: &[u8]) {
    out.push(kind);
    out.push(value.len() as u8 + 2);
    out.extend_from_slice(value);
}

/// One option as `(type, value, whole)`.
type Opt<'a> = (u8, &'a [u8], &'a [u8]);

/// The options of a control packet; `None` when one overruns.
fn options(mut data: &[u8]) -> Option<Vec<Opt<'_>>> {
    let mut out = Vec::new();
    while !data.is_empty() {
        let len = usize::from(*data.get(1)?);
        if len < 2 || len > data.len() {
            return None;
        }
        out.push((data[0], &data[2..len], &data[..len]));
        data = &data[len..];
    }
    Some(out)
}

fn ipv4(value: &[u8]) -> Option<Ipv4Addr> {
    <[u8; 4]>::try_from(value).ok().map(Ipv4Addr::from)
}

impl Ppp {
    pub(crate) fn new(user: &str, password: &str, mru: u16, now: Instant) -> Self {
        let mut ppp = Self {
            user: user.to_owned(),
            password: password.to_owned(),
            mru,
            magic: u32::from_be_bytes(random()),
            phase: Phase::Lcp,
            out: Vec::new(),
            next_id: 0,
            pending: None,
            sent: now,
            retries: 0,
            send_mru: true,
            send_magic: true,
            lcp_naks: 0,
            our_lcp_done: false,
            their_lcp_done: false,
            auth: None,
            expected: None,
            encrypt: false,
            auth_nak: false,
            response: None,
            ccp_bits: mppe::STATELESS | mppe::KEY_128,
            ccp_naks: 0,
            sender: None,
            receiver: None,
            plain: Vec::new(),
            address: Ipv4Addr::UNSPECIFIED,
            dns: [Some(Ipv4Addr::UNSPECIFIED); 2],
            gateway: Ipv4Addr::UNSPECIFIED,
            our_ip_done: false,
            their_ip_done: false,
            ipcp_started: false,
            ipcp_naks: 0,
            unanswered: 0,
        };
        ppp.request_lcp(now);
        ppp
    }

    /// Require MPPE-128, as a link with no protection of its own does.
    pub(crate) fn encrypted(mut self) -> Self {
        self.encrypt = true;
        self
    }

    pub(crate) fn failure(&self) -> Option<Failure> {
        match self.phase {
            Phase::Dead(failure) => Some(failure),
            _ => None,
        }
    }

    /// The address, once the link carries IPv4.
    pub(crate) fn lease(&self) -> Option<Lease> {
        (self.phase == Phase::Open).then(|| Lease {
            address: self.address,
            gateway: self.gateway,
            dns: self
                .dns
                .iter()
                .flatten()
                .copied()
                .filter(|dns| !dns.is_unspecified())
                .collect(),
        })
    }

    /// Frames waiting to be sent.
    pub(crate) fn take_output(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.out)
    }

    /// Wrap an IPv4 packet for the link.
    pub(crate) fn ip_frame(&mut self, ip: &[u8]) -> Vec<u8> {
        match &mut self.sender {
            Some(sender) => frame(COMPRESSED, &sender.seal(IPV4, ip)),
            None => frame(IPV4, ip),
        }
    }

    /// Ask the server to end the link. It is over once [`Self::failure`]
    /// says so; a server that never answers is the caller's to give up on.
    pub(crate) fn close(&mut self) {
        if self.failure().is_none() {
            let id = self.id();
            self.out.push(frame(LCP, &packet(TERM_REQ, id, &[])));
        }
    }

    fn id(&mut self) -> u8 {
        self.next_id = self.next_id.wrapping_add(1);
        self.next_id
    }

    fn fail(&mut self, failure: Failure) {
        if self.failure().is_none() {
            self.phase = Phase::Dead(failure);
            self.pending = None;
        }
    }

    fn request(&mut self, protocol: u16, id: u8, body: Vec<u8>, now: Instant) {
        let framed = frame(protocol, &body);
        self.out.push(framed.clone());
        self.pending = Some((protocol, id, framed));
        self.sent = now;
        self.retries = 0;
    }

    fn request_lcp(&mut self, now: Instant) {
        let mut data = Vec::new();
        if self.send_mru {
            option(&mut data, OPT_MRU, &self.mru.to_be_bytes());
        }
        if self.send_magic {
            option(&mut data, OPT_MAGIC, &self.magic.to_be_bytes());
        }
        let id = self.id();
        self.request(LCP, id, packet(CONF_REQ, id, &data), now);
    }

    fn request_ipcp(&mut self, now: Instant) {
        let mut data = Vec::new();
        option(&mut data, OPT_IP, &self.address.octets());
        for (kind, dns) in [OPT_DNS, OPT_DNS2].into_iter().zip(self.dns) {
            if let Some(dns) = dns {
                option(&mut data, kind, &dns.octets());
            }
        }
        let id = self.id();
        self.ipcp_started = true;
        self.request(IPCP, id, packet(CONF_REQ, id, &data), now);
    }

    /// Retransmit what went unanswered and check the link is alive. Call at
    /// least once a second.
    pub(crate) fn on_timer(&mut self, now: Instant) {
        if self.failure().is_some() {
            return;
        }
        let waited = now.saturating_duration_since(self.sent);
        if let Some((_, _, framed)) = &self.pending {
            if waited >= RETRY {
                if self.retries >= MAX_RETRIES {
                    return self.fail(Failure::Silent);
                }
                self.out.push(framed.clone());
                self.retries += 1;
                self.sent = now;
            }
        } else if self.phase == Phase::Open && waited >= ECHO_EVERY {
            if self.unanswered >= MAX_UNANSWERED {
                return self.fail(Failure::Silent);
            }
            self.unanswered += 1;
            self.sent = now;
            let id = self.id();
            let echo = packet(ECHO_REQ, id, &self.magic.to_be_bytes());
            self.out.push(frame(LCP, &echo));
        } else if self.phase != Phase::Open && waited >= RETRY * MAX_RETRIES {
            // Waiting on the server's move, as with a CHAP challenge.
            self.fail(Failure::Silent);
        }
    }

    /// Take a frame from the server. Returns the IPv4 packet it carried.
    pub(crate) fn receive<'a>(&'a mut self, data: &'a [u8], now: Instant) -> Option<&'a [u8]> {
        let data = data.strip_prefix(&[0xff, 0x03]).unwrap_or(data);
        // The protocol field may have been shortened to its odd second byte.
        let (protocol, payload) = match data {
            [first, rest @ ..] if first & 1 == 1 => (u16::from(*first), rest),
            [high, low, rest @ ..] => (u16::from_be_bytes([*high, *low]), rest),
            _ => return None,
        };
        if protocol == IPV4 {
            // Nothing in the clear is taken where packets have to be encrypted.
            if self.phase == Phase::Open && !self.encrypt {
                self.unanswered = 0;
                return Some(payload);
            }
            return None;
        }
        if protocol == COMPRESSED && self.encrypt {
            return self.decrypt(payload);
        }
        if self.failure().is_some() || payload.len() < 4 {
            return None;
        }
        let len = usize::from(u16::from_be_bytes([payload[2], payload[3]]));
        if len < 4 || len > payload.len() {
            return None;
        }
        let (code, id, body) = (payload[0], payload[1], &payload[4..len]);
        match protocol {
            LCP => self.lcp(code, id, body, now),
            PAP => self.pap(code, body, now),
            CHAP => self.chap(code, id, body, now),
            IPCP if self.our_lcp_done && self.their_lcp_done => self.ipcp(code, id, body, now),
            IPCP => {}
            CCP if self.encrypt => {
                if matches!(self.phase, Phase::Encryption | Phase::Network | Phase::Open) {
                    self.ccp(code, id, body, now);
                }
            }
            other => {
                if self.phase == Phase::Lcp {
                    return None;
                }
                // Compression, IPv6 and anything else we do not speak.
                let max_body = usize::from(self.mru.saturating_sub(6));
                let mut rejected = Vec::with_capacity((2 + len).min(max_body));
                rejected.extend_from_slice(&other.to_be_bytes());
                let keep = len.min(max_body.saturating_sub(2));
                rejected.extend_from_slice(&payload[..keep]);
                let id = self.id();
                self.out.push(frame(LCP, &packet(PROTO_REJ, id, &rejected)));
            }
        }
        None
    }

    fn lcp(&mut self, code: u8, id: u8, body: &[u8], now: Instant) {
        let ours = matches!(self.pending, Some((LCP, pending, _)) if pending == id);
        match code {
            CONF_REQ => self.their_lcp(id, body, now),
            CONF_ACK if ours => {
                self.pending = None;
                self.our_lcp_done = true;
                self.sent = now;
                self.lcp_open(now);
            }
            CONF_NAK | CONF_REJ if ours && self.phase == Phase::Lcp => {
                self.lcp_naks = self.lcp_naks.saturating_add(1);
                if self.lcp_naks > MAX_NAKS {
                    return self.fail(Failure::Closed);
                }
                for (kind, value, _) in options(body).unwrap_or_default() {
                    match (code, kind) {
                        (CONF_NAK, OPT_MRU) if value.len() == 2 => {
                            self.mru = u16::from_be_bytes([value[0], value[1]]).min(self.mru);
                        }
                        (CONF_NAK, OPT_MAGIC) => self.magic = u32::from_be_bytes(random()),
                        (CONF_REJ, OPT_MRU) => self.send_mru = false,
                        (CONF_REJ, OPT_MAGIC) => self.send_magic = false,
                        _ => {}
                    }
                }
                self.request_lcp(now);
            }
            TERM_REQ => {
                self.out.push(frame(LCP, &packet(TERM_ACK, id, &[])));
                self.fail(Failure::Closed);
            }
            TERM_ACK => self.fail(Failure::Closed),
            ECHO_REQ => {
                let mut reply = self.magic.to_be_bytes().to_vec();
                reply.extend_from_slice(body.get(4..).unwrap_or_default());
                self.out.push(frame(LCP, &packet(ECHO_REPLY, id, &reply)));
                self.unanswered = 0;
            }
            ECHO_REPLY => self.unanswered = 0,
            PROTO_REJ if self.encrypt && body.starts_with(&CCP.to_be_bytes()) => {
                self.fail(Failure::NoEncryption);
            }
            _ => {}
        }
    }

    /// Answer the options the server wants for its direction.
    fn their_lcp(&mut self, id: u8, body: &[u8], now: Instant) {
        let Some(asked) = options(body) else {
            return;
        };
        let (mut rejected, mut nak) = (Vec::new(), Vec::new());
        let mut auth = None;
        for (kind, value, whole) in asked {
            match kind {
                OPT_MRU | OPT_ACCM | OPT_MAGIC | OPT_PFC | OPT_ACFC => {}
                OPT_AUTH => {
                    if self.encrypt && value != [0xc2, 0x23, CHAP_MSV2] {
                        if std::mem::replace(&mut self.auth_nak, true) {
                            return self.fail(Failure::NoEncryption);
                        }
                        option(&mut nak, OPT_AUTH, &[0xc2, 0x23, CHAP_MSV2]);
                        continue;
                    }
                    auth = match value {
                        [0xc0, 0x23] => Some(Auth::Pap),
                        [0xc2, 0x23, CHAP_MD5] => Some(Auth::Md5),
                        [0xc2, 0x23, CHAP_MSV2] => Some(Auth::MsChapV2),
                        _ => {
                            option(&mut nak, OPT_AUTH, &[0xc2, 0x23, CHAP_MSV2]);
                            None
                        }
                    };
                }
                _ => rejected.extend_from_slice(whole),
            }
        }
        let (code, answer) = if !rejected.is_empty() {
            (CONF_REJ, rejected)
        } else if !nak.is_empty() {
            (CONF_NAK, nak)
        } else {
            (CONF_ACK, body.to_vec())
        };
        self.out.push(frame(LCP, &packet(code, id, &answer)));
        if code == CONF_ACK && self.encrypt && auth.is_none() {
            // No sign-in, so nothing to make keys from.
            return self.fail(Failure::NoEncryption);
        }
        if code == CONF_ACK {
            self.auth = auth;
            self.their_lcp_done = true;
            self.sent = now;
            self.lcp_open(now);
        }
    }

    fn lcp_open(&mut self, now: Instant) {
        if self.phase != Phase::Lcp || !(self.our_lcp_done && self.their_lcp_done) {
            return;
        }
        match self.auth {
            None => self.authenticated(now),
            Some(Auth::Pap) => {
                self.phase = Phase::Auth;
                let mut body = Vec::new();
                for field in [&self.user, &self.password] {
                    let field = &field.as_bytes()[..field.len().min(255)];
                    body.push(field.len() as u8);
                    body.extend_from_slice(field);
                }
                let id = self.id();
                self.request(PAP, id, packet(1, id, &body), now);
            }
            // The server sends the challenge.
            Some(Auth::Md5 | Auth::MsChapV2) => self.phase = Phase::Auth,
        }
    }

    fn authenticated(&mut self, now: Instant) {
        if !matches!(self.phase, Phase::Lcp | Phase::Auth) {
            return;
        }
        if self.encrypt {
            self.phase = Phase::Encryption;
            self.request_ccp(now);
        } else {
            self.phase = Phase::Network;
            self.request_ipcp(now);
        }
    }

    fn request_ccp(&mut self, now: Instant) {
        let mut data = Vec::new();
        option(&mut data, OPT_MPPE, &self.ccp_bits.to_be_bytes());
        let id = self.id();
        self.request(CCP, id, packet(CONF_REQ, id, &data), now);
    }

    /// Negotiate MPPE-128, without compression. Each end's request says how it
    /// wants to be sent to.
    fn ccp(&mut self, code: u8, id: u8, body: &[u8], now: Instant) {
        let ours = matches!(self.pending, Some((CCP, pending, _)) if pending == id);
        let Some(response) = self.response else {
            return self.fail(Failure::NoEncryption);
        };
        let (send_key, receive_key) = mppe::start_keys(&self.password, &response);
        match code {
            CONF_REQ => {
                let Some(asked) = options(body) else { return };
                let mut rejected = Vec::new();
                let mut bits = None;
                for (kind, value, whole) in asked {
                    match (kind, <[u8; 4]>::try_from(value)) {
                        (OPT_MPPE, Ok(value)) => bits = Some(u32::from_be_bytes(value)),
                        _ => rejected.extend_from_slice(whole),
                    }
                }
                let wanted = bits.unwrap_or(0) & (mppe::STATELESS | mppe::KEY_128);
                let (code, answer) = if !rejected.is_empty() {
                    (CONF_REJ, rejected)
                } else if bits != Some(wanted) || wanted & mppe::KEY_128 == 0 {
                    self.ccp_naks += 1;
                    if bits.is_none() || self.ccp_naks > 3 {
                        return self.fail(Failure::NoEncryption);
                    }
                    let mut nak = Vec::new();
                    let offer = (wanted & mppe::STATELESS) | mppe::KEY_128;
                    option(&mut nak, OPT_MPPE, &offer.to_be_bytes());
                    (CONF_NAK, nak)
                } else {
                    // A repeat of what was agreed must not restart the keys.
                    if self.sender.is_none() {
                        let stateless = wanted & mppe::STATELESS != 0;
                        self.sender = Some(mppe::Sender::new(send_key, stateless));
                    }
                    (CONF_ACK, body.to_vec())
                };
                self.out.push(frame(CCP, &packet(code, id, &answer)));
            }
            CONF_ACK if ours => {
                self.pending = None;
                let stateless = self.ccp_bits & mppe::STATELESS != 0;
                self.receiver = Some(mppe::Receiver::new(receive_key, stateless));
            }
            CONF_NAK if ours => {
                let offered =
                    options(body)
                        .unwrap_or_default()
                        .into_iter()
                        .find_map(|(kind, value, _)| {
                            let value = <[u8; 4]>::try_from(value).ok()?;
                            (kind == OPT_MPPE).then(|| u32::from_be_bytes(value))
                        });
                self.ccp_naks += 1;
                match offered {
                    Some(bits) if bits & mppe::KEY_128 != 0 && self.ccp_naks <= 3 => {
                        self.ccp_bits = (bits & mppe::STATELESS) | mppe::KEY_128;
                        self.request_ccp(now);
                    }
                    _ => self.fail(Failure::NoEncryption),
                }
            }
            CONF_REJ if ours => self.fail(Failure::NoEncryption),
            TERM_REQ => {
                self.out.push(frame(CCP, &packet(TERM_ACK, id, &[])));
                self.fail(Failure::NoEncryption);
            }
            RESET_REQ => {
                if let Some(sender) = &mut self.sender {
                    sender.reset();
                }
                self.out.push(frame(CCP, &packet(RESET_ACK, id, &[])));
            }
            _ => {}
        }
        if self.phase == Phase::Encryption && self.sender.is_some() && self.receiver.is_some() {
            self.phase = Phase::Network;
            self.request_ipcp(now);
        }
    }

    /// The IPv4 packet inside an MPPE one.
    fn decrypt(&mut self, packet_body: &[u8]) -> Option<&[u8]> {
        let opened = self.receiver.as_mut()?.open(packet_body);
        match opened {
            mppe::Opened::Plain(plain) => self.plain = plain,
            mppe::Opened::Lost => {
                let id = self.id();
                self.out.push(frame(CCP, &packet(RESET_REQ, id, &[])));
                return None;
            }
            mppe::Opened::Nothing => return None,
        }
        if self.phase != Phase::Open {
            return None;
        }
        let ip = self
            .plain
            .strip_prefix(&IPV4.to_be_bytes())
            .or_else(|| self.plain.strip_prefix(&[IPV4 as u8]));
        if ip.is_some() {
            self.unanswered = 0;
        }
        ip
    }

    fn pap(&mut self, code: u8, _body: &[u8], now: Instant) {
        if self.phase != Phase::Auth || self.auth != Some(Auth::Pap) {
            return;
        }
        match code {
            2 => {
                self.pending = None;
                self.authenticated(now);
            }
            3 => self.fail(Failure::Refused),
            _ => {}
        }
    }

    fn chap(&mut self, code: u8, id: u8, body: &[u8], now: Instant) {
        let Some(auth) = self.auth else { return };
        if !matches!(auth, Auth::Md5 | Auth::MsChapV2) {
            return;
        }
        match code {
            // A challenge, which the server may repeat at any time.
            1 => {
                let Some((&size, rest)) = body.split_first() else {
                    return;
                };
                let Some(challenge) = rest.get(..usize::from(size)) else {
                    return;
                };
                let mut response = match auth {
                    Auth::Md5 => {
                        let mut hash = Md5::new();
                        hash.update([id]);
                        hash.update(self.password.as_bytes());
                        hash.update(challenge);
                        hash.finalize().to_vec()
                    }
                    Auth::MsChapV2 => {
                        let Ok(server) = <[u8; 16]>::try_from(challenge) else {
                            return;
                        };
                        let peer: [u8; 16] = random();
                        let nt = mschap::nt_response(&server, &peer, &self.user, &self.password);
                        // The keys start from the first answer.
                        self.response.get_or_insert(nt);
                        self.expected = Some(mschap::authenticator_response(
                            &server,
                            &peer,
                            &self.user,
                            &self.password,
                            &nt,
                        ));
                        let mut value = peer.to_vec();
                        value.extend_from_slice(&[0; 8]);
                        value.extend_from_slice(&nt);
                        value.push(0);
                        value
                    }
                    Auth::Pap => return,
                };
                response.insert(0, response.len() as u8);
                response.extend_from_slice(self.user.as_bytes());
                self.out.push(frame(CHAP, &packet(2, id, &response)));
                self.sent = now;
            }
            3 => {
                if auth == Auth::MsChapV2 {
                    let proven = self
                        .expected
                        .as_ref()
                        .is_some_and(|expected| body.starts_with(expected.as_bytes()));
                    if !proven {
                        return self.fail(Failure::ServerUnproven);
                    }
                }
                self.authenticated(now);
            }
            4 => self.fail(Failure::Refused),
            _ => {}
        }
    }

    fn ipcp(&mut self, code: u8, id: u8, body: &[u8], now: Instant) {
        // A server may start on the network before its success has arrived.
        let ours = matches!(self.pending, Some((IPCP, pending, _)) if pending == id);
        match code {
            CONF_REQ => {
                let Some(asked) = options(body) else { return };
                let mut rejected = Vec::new();
                for (kind, value, whole) in asked {
                    match (kind, ipv4(value)) {
                        (OPT_IP, Some(gateway)) => self.gateway = gateway,
                        _ => rejected.extend_from_slice(whole),
                    }
                }
                let (code, answer) = if rejected.is_empty() {
                    self.their_ip_done = true;
                    (CONF_ACK, body.to_vec())
                } else {
                    (CONF_REJ, rejected)
                };
                self.out.push(frame(IPCP, &packet(code, id, &answer)));
            }
            CONF_ACK if ours => {
                self.pending = None;
                self.our_ip_done = true;
            }
            CONF_NAK | CONF_REJ if ours && self.phase == Phase::Network => {
                self.ipcp_naks = self.ipcp_naks.saturating_add(1);
                if self.ipcp_naks > MAX_NAKS {
                    return self.fail(Failure::NoAddress);
                }
                for (kind, value, _) in options(body).unwrap_or_default() {
                    let given = (code == CONF_NAK).then(|| ipv4(value)).flatten();
                    match kind {
                        OPT_IP => match given {
                            Some(address) => self.address = address,
                            None => return self.fail(Failure::NoAddress),
                        },
                        OPT_DNS => self.dns[0] = given,
                        OPT_DNS2 => self.dns[1] = given,
                        _ => {}
                    }
                }
                self.request_ipcp(now);
            }
            TERM_REQ => {
                self.out.push(frame(IPCP, &packet(TERM_ACK, id, &[])));
                self.fail(Failure::NoAddress);
            }
            _ => {}
        }
        if self.phase == Phase::Network && self.our_ip_done && self.their_ip_done {
            if self.address.is_unspecified() {
                self.fail(Failure::NoAddress);
            } else {
                self.phase = Phase::Open;
                self.sent = now;
            }
        }
    }
}

#[cfg(test)]
#[path = "ppp_tests.rs"]
mod tests;
