//! IP fragments on the TUN device.
//!
//! An app's datagram larger than the MTU reaches the device in pieces, and
//! only the first one names the ports. The pieces are put back together before
//! the packet is looked at; replies larger than the MTU are cut the same way.

use std::collections::{BTreeMap, HashMap};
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
    /// Disjoint, non-empty payload slices keyed by byte offset.
    pieces: BTreeMap<usize, Vec<u8>>,
    /// Sum of stored payload byte lengths across `pieces` (bounded to `u16::MAX`).
    stored_bytes: usize,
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
        let end = piece.at.checked_add(piece.body.len())?;
        // Every non-last fragment must carry a non-empty multiple of 8 bytes.
        if end > usize::from(u16::MAX)
            || (!piece.last && (piece.body.is_empty() || !piece.body.len().is_multiple_of(8)))
        {
            return None;
        }
        if !self.0.contains_key(&piece.key) && self.0.len() >= MAX_OPEN {
            self.0.retain(|_, open| open.since.elapsed() < KEEP);
            if self.0.len() >= MAX_OPEN {
                return None;
            }
        }
        let proto = piece.key.proto;
        let mut slot = match self.0.entry(piece.key) {
            std::collections::hash_map::Entry::Occupied(slot) => slot,
            std::collections::hash_map::Entry::Vacant(slot) => slot.insert_entry(Open {
                since: Instant::now(),
                header: None,
                pieces: BTreeMap::new(),
                stored_bytes: 0,
                total: None,
            }),
        };
        let open = slot.get_mut();
        if open.since.elapsed() >= KEEP {
            *open = Open {
                since: Instant::now(),
                header: None,
                pieces: BTreeMap::new(),
                stored_bytes: 0,
                total: None,
            };
        }
        // Reject conflicting final lengths or fragments extending past the declared end.
        if let Some(existing_total) = open.total {
            if (piece.last && end != existing_total) || end > existing_total {
                return None;
            }
        } else if piece.last
            && open
                .pieces
                .last_key_value()
                .is_some_and(|(&at, body)| at + body.len() > end)
        {
            return None;
        }
        // Check immediate BTreeMap neighbors in O(log N) to reject overlapping byte ranges.
        let mut duplicate = false;
        if !piece.body.is_empty() {
            if let Some((&prev_at, prev_body)) = open.pieces.range(..=piece.at).next_back() {
                if prev_at == piece.at {
                    if prev_body.as_slice() == piece.body {
                        duplicate = true;
                    } else {
                        return None;
                    }
                } else if prev_at + prev_body.len() > piece.at {
                    return None;
                }
            }
            if !duplicate {
                if let Some((&next_at, _)) = open.pieces.range(piece.at..).next() {
                    if end > next_at {
                        return None;
                    }
                }
                let next_stored = open.stored_bytes.checked_add(piece.body.len())?;
                if next_stored > usize::from(u16::MAX) {
                    return None;
                }
            }
        }
        if !piece.body.is_empty() && !duplicate {
            open.pieces.insert(piece.at, piece.body.to_vec());
            open.stored_bytes += piece.body.len();
        }
        if piece.at == 0 && open.header.is_none() {
            open.header = Some(piece.header.to_vec());
        }
        if piece.last {
            open.total = Some(end);
        }
        let (total, true) = (open.total?, open.header.is_some()) else {
            return None;
        };
        if open.stored_bytes != total {
            return None;
        }
        let mut reached = 0;
        for (&at, body) in &open.pieces {
            if at != reached {
                return None;
            }
            reached += body.len();
        }
        if reached != total {
            return None;
        }
        let open = slot.remove();
        let mut whole = open.header?;
        for body in open.pieces.values() {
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
    let (header, extra) = if v6 { (40, 8) } else { (20, 0) };
    // The IPv6 floor, and enough for any IPv4 header.
    let room = mtu.max(576).saturating_sub(header + extra) & !7;
    if pkt.len() <= mtu || pkt.len() <= header {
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

    fn v4_fragment(id: u16, offset_bytes: usize, more: bool, body: &[u8]) -> Vec<u8> {
        let total = (20 + body.len()) as u16;
        let mut pkt = vec![0u8; 20 + body.len()];
        pkt[0] = 0x45;
        pkt[2..4].copy_from_slice(&total.to_be_bytes());
        pkt[4..6].copy_from_slice(&id.to_be_bytes());
        let field = ((offset_bytes / 8) as u16) | if more { 0x2000 } else { 0 };
        pkt[6..8].copy_from_slice(&field.to_be_bytes());
        pkt[8] = 64;
        pkt[9] = 17;
        pkt[12..16].copy_from_slice(&[198, 18, 0, 2]);
        pkt[16..20].copy_from_slice(&[203, 0, 113, 5]);
        pkt[20..].copy_from_slice(body);
        pkt
    }

    #[test]
    fn overlapping_fragments_are_rejected_and_stored_bytes_stay_bounded() {
        let mut r = Reassembler::default();
        // First fragment occupies [0..16), next overlaps [8..24) and [8..16).
        assert!(r.accept(v4_fragment(7, 0, true, &[1; 16])).is_none());
        assert!(r.accept(v4_fragment(7, 8, true, &[2; 16])).is_none());
        // Different payload at the same offset is also rejected as an overlap.
        assert!(r.accept(v4_fragment(7, 0, true, &[9; 16])).is_none());
        // Overlap with a following fragment [32..48) via [24..40) is rejected.
        assert!(r.accept(v4_fragment(7, 32, true, &[3; 16])).is_none());
        assert!(r.accept(v4_fragment(7, 24, true, &[4; 16])).is_none());
        let open = r.0.values().next().unwrap();
        assert_eq!(open.pieces.len(), 2);
        assert_eq!(open.stored_bytes, 32);

        // Many overlapping fragments across offsets cannot exceed u16::MAX bytes.
        let mut flood = Reassembler::default();
        for offset in (0..4096).step_by(8) {
            let _ = flood.accept(v4_fragment(9, offset, true, &[0xAA; 1024]));
        }
        let open = flood.0.values().next().unwrap();
        assert!(open.stored_bytes <= usize::from(u16::MAX));
        assert_eq!(
            open.stored_bytes,
            open.pieces.values().map(Vec::len).sum::<usize>()
        );
    }

    #[test]
    fn empty_non_last_and_conflicting_last_totals_are_rejected() {
        let mut r = Reassembler::default();
        // Empty non-last fragment must be dropped without occupying a slot.
        assert!(r.accept(v4_fragment(11, 0, true, &[])).is_none());
        assert!(r.0.is_empty());

        // Real fragmented packet whose final total is established first.
        let (whole, payload) = datagram(false, 2_000);
        let mut pieces = split(whole, 1500, 42);
        let first = pieces.remove(0);
        let last = pieces.remove(0);
        assert!(r.accept(last).is_none());
        // A conflicting last fragment with a different end must not overwrite `open.total`.
        let bogus_last = v4_fragment(42, 8, false, &[0; 12]);
        assert!(r.accept(bogus_last).is_none());
        // A fragment extending past the already-declared total is rejected.
        let past_end = v4_fragment(42, 2_400, true, &[0; 16]);
        assert!(r.accept(past_end).is_none());
        // The genuine first piece still completes the packet cleanly.
        let done = r.accept(first).unwrap();
        assert_eq!(parse_ip_packet(&done).unwrap().payload, payload);
        assert!(r.0.is_empty());
    }
}
