//! MPPE (RFC 3078) with 128-bit keys derived from the MS-CHAP-V2 sign-in
//! (RFC 3079): the only encryption PPTP has. Its RC4 and SHA-1 are what the
//! protocol fixes, and it is weak by today's standards.

use super::mschap;
use ring::digest::{Context, SHA1_FOR_LEGACY_USE_ONLY};

/// CCP option bits of MPPE: stateless mode and the three key lengths.
pub(super) const STATELESS: u32 = 0x0100_0000;
pub(super) const KEY_128: u32 = 0x0000_0040;

const FLUSHED: u16 = 0x8000;
const ENCRYPTED: u16 = 0x1000;
const COUNT: u16 = 0x0fff;
const MAX_STATELESS_JUMP: u16 = 128;

const MASTER: &[u8] = b"This is the MPPE Master Key";
const CLIENT_SEND: &[u8] =
    b"On the client side, this is the send key; on the server side, it is the receive key.";
const CLIENT_RECEIVE: &[u8] =
    b"On the client side, this is the receive key; on the server side, it is the send key.";

fn sha1(parts: &[&[u8]]) -> [u8; 20] {
    let mut hash = Context::new(&SHA1_FOR_LEGACY_USE_ONLY);
    for part in parts {
        hash.update(part);
    }
    let mut out = [0; 20];
    out.copy_from_slice(hash.finish().as_ref());
    out
}

fn first16(digest: [u8; 20]) -> [u8; 16] {
    let mut out = [0; 16];
    out.copy_from_slice(&digest[..16]);
    out
}

/// The two 128-bit start keys of a connection, as `(client sends, client receives)`.
pub(super) fn start_keys(password: &str, response: &[u8; 24]) -> ([u8; 16], [u8; 16]) {
    let hash_hash = mschap::password_hash_hash(password);
    let master = first16(sha1(&[&hash_hash, response, MASTER]));
    let key = |magic: &[u8]| first16(sha1(&[&master, &[0x00; 40], magic, &[0xf2; 40]]));
    (key(CLIENT_SEND), key(CLIENT_RECEIVE))
}

struct Rc4 {
    state: [u8; 256],
    i: u8,
    j: u8,
}

impl Rc4 {
    fn new(key: &[u8; 16]) -> Self {
        let mut state = [0; 256];
        for (i, byte) in state.iter_mut().enumerate() {
            *byte = i as u8;
        }
        let mut j = 0u8;
        for i in 0..256 {
            j = j.wrapping_add(state[i]).wrapping_add(key[i % key.len()]);
            state.swap(i, usize::from(j));
        }
        Self { state, i: 0, j: 0 }
    }

    fn apply(&mut self, data: &mut [u8]) {
        for byte in data {
            self.i = self.i.wrapping_add(1);
            self.j = self.j.wrapping_add(self.state[usize::from(self.i)]);
            self.state.swap(usize::from(self.i), usize::from(self.j));
            let at = self.state[usize::from(self.i)].wrapping_add(self.state[usize::from(self.j)]);
            *byte ^= self.state[usize::from(at)];
        }
    }
}

/// One direction's key, which moves on as packets go by.
struct Direction {
    start: [u8; 16],
    key: [u8; 16],
    rc4: Rc4,
    /// Coherency count of the last packet.
    count: u16,
}

impl Direction {
    fn new(start: [u8; 16]) -> Self {
        let key = first16(sha1(&[&start, &[0x00; 40], &start, &[0xf2; 40]]));
        Self {
            start,
            key,
            rc4: Rc4::new(&key),
            count: COUNT,
        }
    }

    fn rekey(&mut self) {
        let interim = first16(sha1(&[&self.start, &[0x00; 40], &self.key, &[0xf2; 40]]));
        let mut key = interim;
        Rc4::new(&interim).apply(&mut key);
        self.key = key;
        self.rc4 = Rc4::new(&key);
    }
}

pub(super) struct Sender {
    direction: Direction,
    stateless: bool,
    /// The peer lost its place and asked for a fresh key.
    reset: bool,
}

impl Sender {
    pub(super) fn new(start: [u8; 16], stateless: bool) -> Self {
        Self {
            direction: Direction::new(start),
            stateless,
            reset: false,
        }
    }

    pub(super) fn reset(&mut self) {
        self.reset = true;
    }

    /// The body of an MPPE packet carrying `protocol` and `data`.
    pub(super) fn seal(&mut self, protocol: u16, data: &[u8]) -> Vec<u8> {
        let direction = &mut self.direction;
        direction.count = (direction.count + 1) & COUNT;
        let mut header = ENCRYPTED | direction.count;
        if self.stateless || direction.count & 0xff == 0xff || self.reset {
            direction.rekey();
            self.reset = false;
            header |= FLUSHED;
        }
        let mut out = Vec::with_capacity(data.len() + 4);
        out.extend_from_slice(&header.to_be_bytes());
        out.extend_from_slice(&protocol.to_be_bytes());
        out.extend_from_slice(data);
        direction.rc4.apply(&mut out[2..]);
        out
    }
}

/// What an MPPE packet turned out to hold.
pub(super) enum Opened {
    /// The protocol field and the data behind it.
    Plain(Vec<u8>),
    /// Packets were lost in stateful mode: ask the peer to start afresh.
    Lost,
    Nothing,
}

pub(super) struct Receiver {
    direction: Direction,
    stateless: bool,
    /// Waiting for a packet with a fresh key.
    lost: bool,
}

impl Receiver {
    pub(super) fn new(start: [u8; 16], stateless: bool) -> Self {
        Self {
            direction: Direction::new(start),
            stateless,
            lost: false,
        }
    }

    pub(super) fn open(&mut self, packet: &[u8]) -> Opened {
        let Some((header, body)) = packet.split_first_chunk::<2>() else {
            return Opened::Nothing;
        };
        let header = u16::from_be_bytes(*header);
        if header & ENCRYPTED == 0 {
            return Opened::Nothing;
        }
        let count = header & COUNT;
        let direction = &mut self.direction;
        if self.stateless {
            // One key change per packet, the lost ones included.
            let steps = count.wrapping_sub(direction.count) & COUNT;
            if steps == 0 || steps > MAX_STATELESS_JUMP {
                return Opened::Nothing;
            }
            for _ in 0..steps {
                direction.rekey();
            }
            direction.count = count;
        } else {
            let delta = count.wrapping_sub(direction.count) & COUNT;
            if delta == 0 || delta > COUNT / 2 {
                return Opened::Nothing;
            }
            let flushed = header & FLUSHED != 0;
            if !self.lost && delta != 1 {
                self.lost = true;
                if !flushed {
                    return Opened::Lost;
                }
            }
            if self.lost {
                if !flushed {
                    return Opened::Lost;
                }
                // Every 256th packet changed the key, seen or not.
                while count & !0xff != direction.count & !0xff {
                    direction.rekey();
                    direction.count = (direction.count + 0x100) & COUNT;
                }
                self.lost = false;
            }
            direction.count = count;
            if flushed {
                direction.rekey();
            }
        }
        let mut plain = body.to_vec();
        direction.rc4.apply(&mut plain);
        Opened::Plain(plain)
    }
}

#[cfg(test)]
#[path = "mppe_tests.rs"]
mod tests;
