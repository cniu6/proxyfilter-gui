//! IP fragments on the TUN device.
//!
//! An app's datagram larger than the MTU reaches the device in pieces, and
//! only the first one names the ports. The pieces are put back together before
//! the packet is looked at; replies larger than the MTU are cut the same way.

use std::collections::HashMap;
use std::net::IpAddr;
use std::time::{Duration, Instant};

/// Datagrams being put together at once. A sender that never finishes them
/// can hold at most this many, each under 64 KiB.
const MAX_OPEN: usize = 64;
/// A missing piece is not coming after this long; both ends are on this host.
const KEEP: Duration = Duration::from_secs(5);
const V6_FRAGMENT: u8 = 44;

#[derive(PartialEq, Eq, Hash)]
struct Key {
    src: IpAddr,
    dst: IpAddr,
    id: u32,
    proto: u8,
}

struct Open {
    since: Instant,
    /// IP header of the finished packet, taken from the first piece.
    header: Option<Vec<u8>>,
    pieces: Vec<(usize, Vec<u8>)>,
    total: Option<usize>,
}

/// One fragment's place in its datagram.
struct Piece<'a> {
    key: Key,
    at: usize,
    last: bool,
    header: &'a [u8],
    body: &'a [u8],
}

fn piece(pkt: &[u8]) -> Option<Piece<'_>> {
    match pkt.first()? >> 4 {
        4 => {
            let ihl = usize::from(pkt[0] & 0x0f) * 4;
            let total = usize::from(u16::from_be_bytes([*pkt.get(2)?, *pkt.get(3)?]));
            let field = u16::from_be_bytes([*pkt.get(6)?, *pkt.get(7)?]);
            if field & 0x3fff == 0 || ihl < 20 {
                return None;
            }
            let v4 = |at: usize| {
                Some(IpAddr::from(
                    <[u8; 4]>::try_from(pkt.get(at..at + 4)?).ok()?,
                ))
            };
            Some(Piece {
                key: Key {
                    src: v4(12)?,
                    dst: v4(16)?,
                    id: u32::from(u16::from_be_bytes([pkt[4], pkt[5]])),
                    proto: pkt[9],
                },
                at: usize::from(field & 0x1fff) * 8,
                last: field & 0x2000 == 0,
                header: pkt.get(..ihl)?,
                body: pkt.get(ihl..total)?,
            })
        }
        6 => {
            if *pkt.get(6)? != V6_FRAGMENT {
                return None;
            }
            let total = 40 + usize::from(u16::from_be_bytes([pkt[4], pkt[5]]));
            let ext = pkt.get(40..48)?;
            let field = u16::from_be_bytes([ext[2], ext[3]]);
            let v6 = |at: usize| {
                Some(IpAddr::from(
                    <[u8; 16]>::try_from(pkt.get(at..at + 16)?).ok()?,
                ))
            };
            Some(Piece {
                key: Key {
                    src: v6(8)?,
                    dst: v6(24)?,
                    id: u32::from_be_bytes([ext[4], ext[5], ext[6], ext[7]]),
                    proto: ext[0],
                },
                at: usize::from(field & 0xfff8),
                last: field & 1 == 0,
                header: pkt.get(..40)?,
                body: pkt.get(48..total)?,
            })
        }
        _ => None,
    }
}

/// Whether `pkt` carries an IPv4 or IPv6 fragment header and needs reassembly.
pub(crate) fn is_fragment(pkt: &[u8]) -> bool {
    piece(pkt).is_some()
}

/// Puts fragmented packets back together.
#[derive(Default)]
pub(crate) struct Reassembler(HashMap<Key, Open>);

impl Reassembler {
    /// Pass a packet through. Whole packets come straight back; a fragment
    /// yields the finished packet once its last missing piece arrives.
    pub fn accept(&mut self, pkt: Vec<u8>) -> Option<Vec<u8>> {
        let Some(piece) = piece(&pkt) else {
            return Some(pkt);
        };
        let end = piece.at + piece.body.len();
        let is_v4 = piece.header.first().is_some_and(|b| b >> 4 == 4);
        let max_end = if is_v4 {
            usize::from(u16::MAX).saturating_sub(piece.header.len())
        } else {
            usize::from(u16::MAX)
        };
        // Every piece must carry payload, and every piece but the last fills whole 8-byte units.
        if piece.body.is_empty()
            || end > max_end
            || (!piece.last && !piece.body.len().is_multiple_of(8))
        {
            return None;
        }
        if !self.0.contains_key(&piece.key) && self.0.len() >= MAX_OPEN {
            self.0.retain(|_, open| open.since.elapsed() < KEEP);
            if self.0.len() >= MAX_OPEN {
                return None;
            }
        }
        let first_header = (piece.at == 0).then(|| piece.header.to_vec());
        let proto = piece.key.proto;
        let mut slot = match self.0.entry(piece.key) {
            std::collections::hash_map::Entry::Occupied(slot) => slot,
            std::collections::hash_map::Entry::Vacant(slot) => slot.insert_entry(Open {
                since: Instant::now(),
                header: None,
                pieces: Vec::new(),
                total: None,
            }),
        };
        let open = slot.get_mut();
        if open.since.elapsed() >= KEEP {
            *open = Open {
                since: Instant::now(),
                header: None,
                pieces: Vec::new(),
                total: None,
            };
        }
        if piece.last {
            if open.total.is_some_and(|prev| prev != end) {
                slot.remove();
                return None;
            }
            open.total = Some(end);
        } else if open.total.is_some_and(|total| end > total) {
            slot.remove();
            return None;
        }
        match open.pieces.binary_search_by_key(&piece.at, |(at, _)| *at) {
            Ok(idx) => {
                if open.pieces[idx].1.len() != piece.body.len() {
                    slot.remove();
                    return None;
                }
            }
            Err(place) => {
                let overlaps_prev = place > 0
                    && open.pieces[place - 1].0 + open.pieces[place - 1].1.len() > piece.at;
                let overlaps_next = place < open.pieces.len() && end > open.pieces[place].0;
                if overlaps_prev || overlaps_next {
                    slot.remove();
                    return None;
                }
                open.pieces.insert(place, (piece.at, piece.body.to_vec()));
            }
        }
        if first_header.is_some() {
            open.header = first_header;
        }
        let (total, true) = (open.total?, open.header.is_some()) else {
            return None;
        };
        if open
            .header
            .as_ref()
            .is_some_and(|h| h[0] >> 4 == 4 && h.len() + total > usize::from(u16::MAX))
        {
            slot.remove();
            return None;
        }
        let mut reached = 0;
        for (at, body) in &open.pieces {
            if *at != reached {
                // A gap, or an overlap, which no sane sender produces.
                return None;
            }
            reached += body.len();
        }
        if reached != total {
            return None;
        }
        let open = slot.remove();
        let mut whole = open.header?;
        for (_, body) in &open.pieces {
            whole.extend_from_slice(body);
        }
        finish(&mut whole, proto).then_some(whole)
    }
}

/// Turn the first piece's header into that of an unfragmented packet.
fn finish(pkt: &mut [u8], proto: u8) -> bool {
    if pkt[0] >> 4 == 4 {
        let Ok(total) = u16::try_from(pkt.len()) else {
            return false;
        };
        pkt[2..4].copy_from_slice(&total.to_be_bytes());
        pkt[6..8].fill(0);
    } else {
        let Ok(payload) = u16::try_from(pkt.len() - 40) else {
            return false;
        };
        pkt[4..6].copy_from_slice(&payload.to_be_bytes());
        pkt[6] = proto;
    }
    crate::windivert_engine::nat::recalc_checksums(pkt)
}

/// Cut a packet we built (no IP options or extension headers) to fit `mtu`.
/// Its transport checksum already covers the whole datagram.
pub(crate) fn split(pkt: Vec<u8>, mtu: usize, id: u32) -> Vec<Vec<u8>> {
    let v6 = pkt.first().is_some_and(|b| b >> 4 == 6);
    let (header, extra, min_mtu) = if v6 { (40, 8, 1280) } else { (20, 0, 576) };
    // Enforce RFC 8200's 1280-byte IPv6 minimum MTU and IPv4's 576-byte floor.
    let effective_mtu = mtu.max(min_mtu);
    let room = effective_mtu.saturating_sub(header + extra) & !7;
    if pkt.len() <= effective_mtu || pkt.len() <= header {
        return vec![pkt];
    }
    let (head, body) = pkt.split_at(header);
    let count = body.len().div_ceil(room);
    body.chunks(room)
        .enumerate()
        .map(|(i, chunk)| {
            let more = i + 1 < count;
            let mut out = Vec::with_capacity(header + extra + chunk.len());
            out.extend_from_slice(head);
            if v6 {
                out[4..6].copy_from_slice(&((extra + chunk.len()) as u16).to_be_bytes());
                out[6] = V6_FRAGMENT;
                let field = (i * room) as u16 | u16::from(more);
                out.extend_from_slice(&[head[6], 0]);
                out.extend_from_slice(&field.to_be_bytes());
                out.extend_from_slice(&id.to_be_bytes());
            } else {
                out[2..4].copy_from_slice(&((header + chunk.len()) as u16).to_be_bytes());
                out[4..6].copy_from_slice(&(id as u16).to_be_bytes());
                let field = (i * room / 8) as u16 | if more { 0x2000 } else { 0 };
                out[6..8].copy_from_slice(&field.to_be_bytes());
                out[10..12].fill(0);
                let sum = super::stack::internet_checksum(0, &out[..20]);
                out[10..12].copy_from_slice(&sum.to_be_bytes());
            }
            out.extend_from_slice(chunk);
            out
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::stack::{build_udp_packet, parse_ip_packet};
    use super::*;

    fn datagram(v6: bool, len: usize) -> (Vec<u8>, Vec<u8>) {
        let payload: Vec<u8> = (0..len).map(|i| (i * 7 % 251) as u8).collect();
        let (src, dst) = if v6 {
            ("[2001:db8::1]:4000", "[2001:db8::2]:53")
        } else {
            ("198.18.0.2:4000", "203.0.113.5:53")
        };
        let pkt = build_udp_packet(src.parse().unwrap(), dst.parse().unwrap(), &payload).unwrap();
        (pkt, payload)
    }

    #[test]
    fn pieces_in_any_order_make_the_original_packet_again() {
        for v6 in [false, true] {
            let (whole, payload) = datagram(v6, 9_001);
            let pieces = split(whole.clone(), 1500, 0x1234_5678);
            assert_eq!(pieces.len(), 7);
            assert!(pieces.iter().all(|p| p.len() <= 1500));
            // A single piece is never read as if it had ports.
            assert!(pieces.iter().all(|p| parse_ip_packet(p).is_none()));
            for turn in 0..pieces.len() {
                let mut order = pieces.clone();
                order.rotate_left(turn);
                order.swap(0, 3);
                // A repeated piece changes nothing.
                order.insert(1, order[0].clone());
                let last = order.pop().unwrap();
                let mut r = Reassembler::default();
                assert!(order.into_iter().all(|p| r.accept(p).is_none()));
                let done = r.accept(last).unwrap();
                assert!(parse_ip_packet(&done).unwrap().payload == payload);
                // Ports and checksum too; an IPv4 header keeps its fragment id.
                let header = if v6 { 40 } else { 20 };
                assert!(done[header..] == whole[header..]);
                assert!(r.0.is_empty());
            }
        }
    }

    #[test]
    fn whole_packets_pass_and_unfinished_ones_are_bounded() {
        let (small, _) = datagram(false, 100);
        let mut r = Reassembler::default();
        assert_eq!(r.accept(small.clone()), Some(small.clone()));
        assert_eq!(split(small.clone(), 1500, 1), vec![small]);
        let (big, _) = datagram(false, 3_000);
        for id in 0..1_000 {
            assert!(r.accept(split(big.clone(), 1500, id).remove(0)).is_none());
        }
        assert_eq!(r.0.len(), MAX_OPEN);
        assert!(r.accept(vec![]).is_some_and(|p| p.is_empty()));
        for len in 1..60 {
            let cut = split(big.clone(), 1500, 5_000).remove(0);
            let _ = r.accept(cut[..len].to_vec());
        }
    }

    #[test]
    fn reassembler_rejects_empty_overlapping_and_conflicting_fragments() {
        let mut r = Reassembler::default();
        // Empty non-last IPv4 fragment (total_len = 20, MF = 1) must not allocate a slot.
        let mut empty_mf = vec![0u8; 20];
        empty_mf[0] = 0x45;
        empty_mf[2..4].copy_from_slice(&20u16.to_be_bytes());
        empty_mf[4..6].copy_from_slice(&77u16.to_be_bytes());
        empty_mf[6..8].copy_from_slice(&0x2000u16.to_be_bytes());
        empty_mf[9] = 17;
        assert!(r.accept(empty_mf).is_none());
        assert!(
            r.0.is_empty(),
            "empty fragment must not occupy reassembly slot"
        );

        // Overlapping fragments at distinct offsets ([0..24] and [8..32]) must be evicted,
        // never accumulated into unbounded memory.
        let make_frag = |offset_units: u16, mf: bool, body_len: usize| {
            let total = 20 + body_len;
            let mut pkt = vec![0xAAu8; total];
            pkt[0] = 0x45;
            pkt[2..4].copy_from_slice(&(total as u16).to_be_bytes());
            pkt[4..6].copy_from_slice(&88u16.to_be_bytes());
            let field = offset_units | if mf { 0x2000 } else { 0 };
            pkt[6..8].copy_from_slice(&field.to_be_bytes());
            pkt[9] = 17;
            pkt[12..16].copy_from_slice(&[198, 18, 0, 2]);
            pkt[16..20].copy_from_slice(&[203, 0, 113, 5]);
            pkt
        };
        assert!(r.accept(make_frag(0, true, 24)).is_none());
        assert_eq!(r.0.len(), 1);
        assert!(r.accept(make_frag(1, true, 24)).is_none()); // offset 8 overlaps [0..24]
        assert!(
            r.0.is_empty(),
            "overlapping fragments must drop the corrupted reassembly entry"
        );

        // Conflicting final fragment total lengths must also drop the entry.
        assert!(r.accept(make_frag(1, false, 16)).is_none()); // total = 24
        assert!(r.accept(make_frag(2, false, 16)).is_none()); // total = 32 conflicts!
        assert!(
            r.0.is_empty(),
            "conflicting last-fragment total lengths must drop the entry"
        );
    }

    #[test]
    fn ipv4_reassembly_rejects_header_plus_payload_overflowing_u16_max() {
        let mut r = Reassembler::default();
        // IPv4 IHL=20, offset=8190*8=65520, body=16 -> header(20) + end(65536) > 65535.
        let body_len = 16usize;
        let total = 20 + body_len;
        let mut pkt = vec![0xBBu8; total];
        pkt[0] = 0x45;
        pkt[2..4].copy_from_slice(&(total as u16).to_be_bytes());
        pkt[4..6].copy_from_slice(&99u16.to_be_bytes());
        let field: u16 = 8190; // last fragment (MF = 0), offset = 65520
        pkt[6..8].copy_from_slice(&field.to_be_bytes());
        pkt[9] = 17;
        pkt[12..16].copy_from_slice(&[198, 18, 0, 2]);
        pkt[16..20].copy_from_slice(&[203, 0, 113, 5]);
        assert!(
            r.accept(pkt).is_none(),
            "fragment whose IPv4 header + end exceeds u16::MAX must be rejected"
        );
        assert!(r.0.is_empty());

        // Even when end == 65520 (<= 65535), header(20) + 65520 = 65540 > 65535.
        let mut pkt2 = vec![0xCCu8; 20 + 8];
        pkt2[0] = 0x45;
        pkt2[2..4].copy_from_slice(&28u16.to_be_bytes());
        pkt2[4..6].copy_from_slice(&100u16.to_be_bytes());
        pkt2[6..8].copy_from_slice(&8189u16.to_be_bytes()); // offset 65512 + 8 = 65520
        pkt2[9] = 17;
        pkt2[12..16].copy_from_slice(&[198, 18, 0, 2]);
        pkt2[16..20].copy_from_slice(&[203, 0, 113, 5]);
        assert!(r.accept(pkt2).is_none());
        assert!(r.0.is_empty());
    }

    #[test]
    fn split_enforces_ipv6_1280_minimum_mtu_and_ipv4_576_floor() {
        // An IPv6 packet of 1000 bytes must never be fragmented below RFC 8200's 1280B floor.
        let (v6_small, _) = datagram(true, 952); // 40 + 8 + 952 = 1000B
        assert_eq!(v6_small.len(), 1000);
        let parts = split(v6_small.clone(), 900, 1);
        assert_eq!(parts.len(), 1, "IPv6 must enforce 1280B minimum MTU");
        assert_eq!(parts[0], v6_small);

        // An IPv6 packet larger than 1280 bytes split with mtu < 1280 uses 1280B chunks.
        let (v6_large, payload) = datagram(true, 2500);
        let parts = split(v6_large, 900, 42);
        assert_eq!(parts.len(), 3);
        assert!(parts.iter().all(|p| p.len() <= 1280));
        assert!(
            parts[0].len() > 900,
            "IPv6 fragment size must use 1280B floor"
        );
        let mut r = Reassembler::default();
        let mut reassembled = None;
        for part in parts {
            reassembled = r.accept(part);
        }
        assert_eq!(
            parse_ip_packet(&reassembled.unwrap()).unwrap().payload,
            payload
        );

        // IPv4 keeps the 576B floor.
        let (v4_large, _) = datagram(false, 1000); // 1028B
        let v4_parts = split(v4_large, 400, 7);
        assert!(v4_parts.len() >= 2);
        assert!(v4_parts.iter().all(|p| p.len() <= 576));
    }
}
