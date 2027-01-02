//! The L2TPv2 client side (RFC 2661): one tunnel carrying one call, whose data
//! messages carry PPP. No I/O here: datagrams go in, datagrams to send come out.

use ring::rand::{SecureRandom, SystemRandom};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

const TYPE: u16 = 0x8000;
const LENGTH: u16 = 0x4000;
const SEQUENCE: u16 = 0x0800;
const OFFSET: u16 = 0x0200;
const VERSION: u16 = 2;
const MANDATORY: u16 = 0x8000;

const SCCRQ: u16 = 1;
const SCCRP: u16 = 2;
const SCCCN: u16 = 3;
const STOP_CCN: u16 = 4;
const HELLO: u16 = 6;
const ICRQ: u16 = 10;
const ICRP: u16 = 11;
const ICCN: u16 = 12;
const CDN: u16 = 14;

const AVP_MESSAGE: u16 = 0;
const AVP_RESULT: u16 = 1;
const AVP_PROTOCOL: u16 = 2;
const AVP_FRAMING: u16 = 3;
const AVP_HOSTNAME: u16 = 7;
const AVP_TUNNEL: u16 = 9;
const AVP_WINDOW: u16 = 10;
const AVP_CHALLENGE: u16 = 11;
const AVP_SESSION: u16 = 14;
const AVP_SERIAL: u16 = 15;
const AVP_FRAMING_TYPE: u16 = 19;
const AVP_SPEED: u16 = 24;

const FIRST_RETRY: Duration = Duration::from_secs(1);
const MAX_RETRIES: u32 = 5;
const HELLO_EVERY: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Failure {
    /// No answer to a control message.
    Silent,
    /// The server closed the tunnel or the call, with its result code.
    Closed(u16),
    /// The server wants a tunnel password, which is not supported.
    TunnelPassword,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Silent => f.write_str("L2TP 服务器没有回应"),
            Self::Closed(code) => write!(f, "L2TP 服务器关闭了连接（结果码 {code}）"),
            Self::TunnelPassword => f.write_str("L2TP 服务器要求隧道密码，暂不支持"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Tunnel,
    Call,
    Open,
    Dead(Failure),
}

pub(crate) struct L2tp {
    state: State,
    local_tunnel: u16,
    local_session: u16,
    peer_tunnel: u16,
    peer_session: u16,
    /// Sequence number of the next control message we send.
    ns: u16,
    /// Sequence number expected from the server.
    nr: u16,
    unacked: VecDeque<(u16, Vec<u8>)>,
    sent: Instant,
    retries: u32,
    out: Vec<Vec<u8>>,
}

fn nonzero() -> u16 {
    let mut bytes = [0; 2];
    let _ = SystemRandom::new().fill(&mut bytes);
    u16::from_be_bytes(bytes).max(1)
}

fn avp(out: &mut Vec<u8>, kind: u16, value: &[u8]) {
    out.extend_from_slice(&(MANDATORY | (value.len() as u16 + 6)).to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&kind.to_be_bytes());
    out.extend_from_slice(value);
}

/// The plain attributes of a control message, vendor ones left out.
fn avps(mut data: &[u8]) -> Vec<(u16, &[u8])> {
    let mut out = Vec::new();
    while data.len() >= 6 {
        let len = usize::from(u16::from_be_bytes([data[0], data[1]]) & 0x03ff);
        if len < 6 || len > data.len() {
            break;
        }
        if data[2..4] == [0, 0] {
            out.push((u16::from_be_bytes([data[4], data[5]]), &data[6..len]));
        }
        data = &data[len..];
    }
    out
}

fn number(value: &[u8]) -> Option<u16> {
    Some(u16::from_be_bytes([*value.first()?, *value.get(1)?]))
}

/// `a` comes before `b` in the wrapping sequence space.
fn before(a: u16, b: u16) -> bool {
    a != b && b.wrapping_sub(a) < 0x8000
}

impl L2tp {
    pub(crate) fn new(now: Instant) -> Self {
        let mut l2tp = Self {
            state: State::Tunnel,
            local_tunnel: nonzero(),
            local_session: nonzero(),
            peer_tunnel: 0,
            peer_session: 0,
            ns: 0,
            nr: 0,
            unacked: VecDeque::new(),
            sent: now,
            retries: 0,
            out: Vec::new(),
        };
        let mut body = Vec::new();
        avp(&mut body, AVP_PROTOCOL, &[1, 0]);
        avp(&mut body, AVP_HOSTNAME, b"proxyfilter");
        avp(&mut body, AVP_FRAMING, &3u32.to_be_bytes());
        avp(&mut body, AVP_TUNNEL, &l2tp.local_tunnel.to_be_bytes());
        avp(&mut body, AVP_WINDOW, &8u16.to_be_bytes());
        l2tp.control(SCCRQ, 0, &body, now);
        l2tp
    }

    pub(crate) fn failure(&self) -> Option<Failure> {
        match self.state {
            State::Dead(failure) => Some(failure),
            _ => None,
        }
    }

    /// Whether PPP frames can be sent.
    pub(crate) fn is_open(&self) -> bool {
        self.state == State::Open
    }

    /// Whether a valid control reply from the server has been accepted.
    pub(crate) fn is_confirmed(&self) -> bool {
        self.peer_tunnel != 0
    }

    pub(crate) fn take_output(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.out)
    }

    /// The data message carrying one PPP frame.
    pub(crate) fn data(&self, frame: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(frame.len() + 8);
        out.extend_from_slice(&(LENGTH | VERSION).to_be_bytes());
        out.extend_from_slice(&(frame.len() as u16 + 8).to_be_bytes());
        out.extend_from_slice(&self.peer_tunnel.to_be_bytes());
        out.extend_from_slice(&self.peer_session.to_be_bytes());
        out.extend_from_slice(frame);
        out
    }

    /// Whether every control message sent has been acknowledged.
    pub(crate) fn settled(&self) -> bool {
        self.unacked.is_empty()
    }

    /// Hang up the call and the tunnel. Sent once and not repeated.
    pub(crate) fn close(&mut self, now: Instant) {
        if self.failure().is_some() {
            return;
        }
        let result = 1u16.to_be_bytes();
        if self.state == State::Open {
            let mut body = Vec::new();
            avp(&mut body, AVP_RESULT, &result);
            avp(&mut body, AVP_SESSION, &self.local_session.to_be_bytes());
            self.control(CDN, self.peer_session, &body, now);
        }
        if self.peer_tunnel != 0 {
            let mut body = Vec::new();
            avp(&mut body, AVP_TUNNEL, &self.local_tunnel.to_be_bytes());
            avp(&mut body, AVP_RESULT, &result);
            self.control(STOP_CCN, 0, &body, now);
        }
        self.state = State::Dead(Failure::Closed(1));
    }

    fn message(&self, session: u16, body: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(body.len() + 12);
        out.extend_from_slice(&(TYPE | LENGTH | SEQUENCE | VERSION).to_be_bytes());
        out.extend_from_slice(&(body.len() as u16 + 12).to_be_bytes());
        out.extend_from_slice(&self.peer_tunnel.to_be_bytes());
        out.extend_from_slice(&session.to_be_bytes());
        out.extend_from_slice(&self.ns.to_be_bytes());
        out.extend_from_slice(&self.nr.to_be_bytes());
        out.extend_from_slice(body);
        out
    }

    fn control(&mut self, kind: u16, session: u16, attributes: &[u8], now: Instant) {
        let mut body = Vec::with_capacity(attributes.len() + 8);
        avp(&mut body, AVP_MESSAGE, &kind.to_be_bytes());
        body.extend_from_slice(attributes);
        let datagram = self.message(session, &body);
        self.out.push(datagram.clone());
        if self.unacked.is_empty() {
            self.sent = now;
            self.retries = 0;
        }
        self.unacked.push_back((self.ns, datagram));
        self.ns = self.ns.wrapping_add(1);
    }

    pub(crate) fn on_timer(&mut self, now: Instant) {
        if self.failure().is_some() {
            return;
        }
        let waited = now.saturating_duration_since(self.sent);
        if let Some((_, datagram)) = self.unacked.front() {
            if waited >= FIRST_RETRY * (1 << self.retries.min(3)) {
                if self.retries >= MAX_RETRIES {
                    self.state = State::Dead(Failure::Silent);
                    return;
                }
                self.out.push(datagram.clone());
                self.retries += 1;
                self.sent = now;
            }
        } else if self.state == State::Open && waited >= HELLO_EVERY {
            self.control(HELLO, 0, &[], now);
        } else if self.state != State::Open && waited >= HELLO_EVERY {
            self.state = State::Dead(Failure::Silent);
        }
    }

    /// Take a datagram from the server. Returns the PPP frame it carried.
    pub(crate) fn receive<'a>(&mut self, data: &'a [u8], now: Instant) -> Option<&'a [u8]> {
        let flags = number(data)?;
        if flags & 0x000f != VERSION {
            return None;
        }
        let mut at = 2;
        let mut word = || {
            let value = number(data.get(at..)?);
            at += 2;
            value
        };
        let length = match flags & LENGTH {
            0 => None,
            _ => Some(usize::from(word()?)),
        };
        let tunnel = word()?;
        let session = word()?;
        let sequence = match flags & SEQUENCE {
            0 => None,
            _ => Some((word()?, word()?)),
        };
        if flags & OFFSET != 0 {
            let pad = usize::from(word()?);
            at += pad;
        }
        let end = length.unwrap_or(data.len()).min(data.len());
        let payload = data.get(at..end)?;
        if tunnel != self.local_tunnel {
            return None;
        }
        if flags & TYPE == 0 {
            return (self.state == State::Open && session == self.local_session).then_some(payload);
        }
        let (ns, nr) = sequence?;
        if !before(self.ns, nr) {
            while self
                .unacked
                .front()
                .is_some_and(|(sent, _)| before(*sent, nr))
            {
                self.unacked.pop_front();
                self.retries = 0;
                self.sent = now;
            }
        }
        // An empty message only acknowledges.
        if payload.is_empty() {
            return None;
        }
        if self.failure().is_some() {
            // The server's own goodbye: acknowledge it, nothing more.
            if ns == self.nr {
                self.nr = self.nr.wrapping_add(1);
                let ack = self.message(0, &[]);
                self.out.push(ack);
            }
            return None;
        }
        if ns != self.nr {
            // A repeat needs acknowledging again; one from ahead will be resent.
            if before(ns, self.nr) {
                let ack = self.message(0, &[]);
                self.out.push(ack);
            }
            return None;
        }
        self.nr = self.nr.wrapping_add(1);
        let before_reply = self.out.len();
        self.handle(&avps(payload), now);
        if self.out.len() == before_reply {
            let ack = self.message(0, &[]);
            self.out.push(ack);
        }
        None
    }

    fn handle(&mut self, attributes: &[(u16, &[u8])], now: Instant) {
        let find = |kind| {
            attributes
                .iter()
                .find(|(k, _)| *k == kind)
                .map(|(_, value)| *value)
        };
        let Some(kind) = find(AVP_MESSAGE).and_then(number) else {
            return;
        };
        match kind {
            SCCRP if self.state == State::Tunnel => {
                let Some(tunnel) = find(AVP_TUNNEL).and_then(number) else {
                    return;
                };
                self.peer_tunnel = tunnel;
                if find(AVP_CHALLENGE).is_some() {
                    self.state = State::Dead(Failure::TunnelPassword);
                    return;
                }
                self.control(SCCCN, 0, &[], now);
                let mut body = Vec::new();
                avp(&mut body, AVP_SESSION, &self.local_session.to_be_bytes());
                avp(&mut body, AVP_SERIAL, &1u32.to_be_bytes());
                self.control(ICRQ, 0, &body, now);
                self.state = State::Call;
            }
            ICRP if self.state == State::Call => {
                let Some(session) = find(AVP_SESSION).and_then(number) else {
                    return;
                };
                self.peer_session = session;
                let mut body = Vec::new();
                avp(&mut body, AVP_SPEED, &100_000_000u32.to_be_bytes());
                avp(&mut body, AVP_FRAMING_TYPE, &1u32.to_be_bytes());
                self.control(ICCN, session, &body, now);
                self.state = State::Open;
            }
            STOP_CCN | CDN => {
                let code = find(AVP_RESULT).and_then(number).unwrap_or(0);
                self.state = State::Dead(Failure::Closed(code));
            }
            _ => {}
        }
    }
}
