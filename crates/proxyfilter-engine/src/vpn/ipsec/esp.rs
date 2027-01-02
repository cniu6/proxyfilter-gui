//! ESP in transport mode (RFC 4303) around the L2TP datagrams: each one keeps a
//! UDP header of its own inside the encryption.

use super::crypto::{random, Cipher, Hash};
use anyhow::Result;

const UDP: u8 = 17;
/// The port L2TP is spoken from inside the tunnel.
pub(in crate::vpn) const CLIENT_PORT: u16 = 1701;

/// One direction of the security association.
pub(in crate::vpn) struct Direction {
    pub spi: u32,
    pub encrypt: Vec<u8>,
    pub authenticate: Vec<u8>,
}

pub(in crate::vpn) struct EspSa {
    cipher: Cipher,
    hash: Hash,
    pub inbound: Direction,
    pub outbound: Direction,
    /// The server's L2TP port.
    pub server_port: u16,
    sent: u32,
    /// Highest sequence number received, and which of the 64 before it were.
    highest: u32,
    window: u64,
}

impl EspSa {
    pub(super) fn new(
        cipher: Cipher,
        hash: Hash,
        inbound: Direction,
        outbound: Direction,
        server_port: u16,
    ) -> Self {
        Self {
            cipher,
            hash,
            inbound,
            outbound,
            server_port,
            sent: 0,
            highest: 0,
            window: 0,
        }
    }

    /// HMAC-SHA1-96 (RFC 2404) or HMAC-SHA-256-128 (RFC 4868).
    fn check_len(&self) -> usize {
        match self.hash {
            Hash::Sha1 => 12,
            Hash::Sha256 => 16,
        }
    }

    pub(in crate::vpn) fn seal(&mut self, datagram: &[u8]) -> Result<Vec<u8>> {
        let udp_len = datagram
            .len()
            .checked_add(8)
            .and_then(|len| u16::try_from(len).ok())
            .ok_or_else(|| anyhow::anyhow!("IPsec datagram is too large"))?;
        // A sequence number must not repeat under one key.
        self.sent = self
            .sent
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("IPsec association is used up"))?;
        let block = self.cipher.block_len();
        let mut plain = Vec::with_capacity(8 + datagram.len() + block + 2);
        plain.extend_from_slice(&CLIENT_PORT.to_be_bytes());
        plain.extend_from_slice(&self.server_port.to_be_bytes());
        plain.extend_from_slice(&udp_len.to_be_bytes());
        // No checksum: the addresses it would cover change on the way.
        plain.extend_from_slice(&[0, 0]);
        plain.extend_from_slice(datagram);
        let padding = (block - (plain.len() + 2) % block) % block;
        plain.extend((1..=padding as u8).collect::<Vec<_>>());
        plain.push(padding as u8);
        plain.push(UDP);
        let iv = random(block)?;
        self.cipher
            .encrypt(&self.outbound.encrypt, &iv, &mut plain)?;
        let mut packet = Vec::with_capacity(8 + iv.len() + plain.len() + self.check_len());
        packet.extend_from_slice(&self.outbound.spi.to_be_bytes());
        packet.extend_from_slice(&self.sent.to_be_bytes());
        packet.extend_from_slice(&iv);
        packet.extend_from_slice(&plain);
        let check = self.hash.hmac(&self.outbound.authenticate, &[&packet]);
        packet.extend_from_slice(&check[..self.check_len()]);
        Ok(packet)
    }

    /// The L2TP datagram inside `packet`; `None` for anything that is not ours,
    /// is altered or came before.
    pub(in crate::vpn) fn open(&mut self, packet: &[u8]) -> Option<Vec<u8>> {
        let block = self.cipher.block_len();
        let body = packet.len().checked_sub(self.check_len())?;
        if body < 8 + 2 * block || u32_at(packet, 0)? != self.inbound.spi {
            return None;
        }
        let (signed, check) = packet.split_at(body);
        let expected = self.hash.hmac(&self.inbound.authenticate, &[signed]);
        let differs = expected
            .iter()
            .zip(check)
            .fold(0, |sum, (a, b)| sum | (a ^ b));
        if differs != 0 {
            return None;
        }
        let sequence = u32_at(packet, 4)?;
        if !self.fresh(sequence) {
            return None;
        }
        let iv = &signed[8..8 + block];
        let mut plain = signed[8 + block..].to_vec();
        self.cipher
            .decrypt(&self.inbound.encrypt, iv, &mut plain)
            .ok()?;
        let next = plain.pop()?;
        let padding = usize::from(plain.pop()?);
        plain.truncate(plain.len().checked_sub(padding)?);
        if next != UDP || plain.len() < 8 {
            return None;
        }
        let from = u16::from_be_bytes([plain[0], plain[1]]);
        let length = usize::from(u16::from_be_bytes([plain[4], plain[5]]));
        if from != self.server_port || length < 8 || length > plain.len() {
            return None;
        }
        Some(plain[8..length].to_vec())
    }

    /// Record `sequence`, refusing one seen before or too old to tell.
    fn fresh(&mut self, sequence: u32) -> bool {
        if sequence == 0 {
            return false;
        }
        if sequence > self.highest {
            let shift = sequence - self.highest;
            self.window = self.window.checked_shl(shift).unwrap_or(0) | 1;
            self.highest = sequence;
            return true;
        }
        let back = self.highest - sequence;
        let Some(bit) = 1u64.checked_shl(back) else {
            return false;
        };
        let seen = self.window & bit != 0;
        self.window |= bit;
        !seen
    }
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..at + 4)?;
    Some(u32::from_be_bytes(bytes.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(cipher: Cipher, hash: Hash) -> (EspSa, EspSa) {
        let direction = |spi: u32| Direction {
            spi,
            encrypt: vec![spi as u8; cipher.key_len()],
            authenticate: vec![spi as u8 + 1; hash.len()],
        };
        // The far side answers from the L2TP port, which here is also 1701.
        (
            EspSa::new(cipher, hash, direction(1000), direction(2000), 1701),
            EspSa::new(cipher, hash, direction(2000), direction(1000), 1701),
        )
    }

    #[test]
    fn a_datagram_comes_out_as_it_went_in_and_only_once() {
        for cipher in [Cipher::Aes128, Cipher::Aes256] {
            for hash in [Hash::Sha1, Hash::Sha256] {
                let (mut near, mut far) = pair(cipher, hash);
                for len in [0, 1, 15, 16, 17, 1400] {
                    let data = vec![9; len];
                    let packet = near.seal(&data).unwrap();
                    assert_eq!(
                        far.open(&packet).as_deref(),
                        Some(&data[..]),
                        "{cipher:?} {len}"
                    );
                    assert_eq!(far.open(&packet), None, "a replay");
                }
                let mut altered = near.seal(b"x").unwrap();
                let last = altered.len() - 20;
                altered[last] ^= 1;
                assert_eq!(far.open(&altered), None);
            }
        }
    }

    #[test]
    fn late_packets_inside_the_window_are_taken_once() {
        let (mut near, mut far) = pair(Cipher::Aes256, Hash::Sha1);
        let packets: Vec<_> = (0..100u8).map(|i| near.seal(&[i]).unwrap()).collect();
        assert!(far.open(&packets[99]).is_some());
        assert!(far.open(&packets[50]).is_some());
        assert!(far.open(&packets[50]).is_none());
        // More than 64 behind the newest.
        assert!(far.open(&packets[3]).is_none());
    }
}
