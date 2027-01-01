//! Ethernet framing around the IP packets the NAT works on.

use crate::windivert_engine::nat;

pub(crate) const HEADER: usize = 14;
pub(crate) const VLAN_TAG: usize = 4;
const MAX_FRAME_LEN: usize = 1514;
const IPV4: [u8; 2] = [0x08, 0x00];
const IPV6: [u8; 2] = [0x86, 0xdd];
const VLAN_8021Q: [u8; 2] = [0x81, 0x00];

/// The adapter a packet was seen on and the Ethernet header it left with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Link {
    pub adapter: usize,
    pub header: [u8; HEADER],
    /// Optional single 802.1Q VLAN tag (`[0x81, 0x00, tci_hi, tci_lo]`).
    pub vlan: Option<[u8; VLAN_TAG]>,
    /// Still going out to the network; cleared to hand it back to this machine.
    pub outbound: bool,
}

impl Link {
    /// Maximum IP packet length that fits inside a 1514-byte `IntermediateBuffer`.
    pub(crate) fn max_ip_mtu(&self) -> usize {
        let overhead = HEADER + if self.vlan.is_some() { VLAN_TAG } else { 0 };
        MAX_FRAME_LEN - overhead
    }
}

/// The header and IP packet of an untagged Ethernet frame; `None` for anything
/// else, which is passed on as it came.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn split(frame: &[u8]) -> Option<([u8; HEADER], &[u8])> {
    let header: [u8; HEADER] = frame.get(..HEADER)?.try_into().ok()?;
    let ethertype = [header[12], header[13]];
    let packet = &frame[HEADER..];
    let version = packet.first()? >> 4;
    ((ethertype == IPV4 && version == 4) || (ethertype == IPV6 && version == 6))
        .then_some((header, packet))
}

/// Parse an Ethernet frame carrying IPv4 or IPv6, including a single 802.1Q VLAN tag.
pub(crate) fn split_link(adapter: usize, frame: &[u8]) -> Option<(Link, &[u8])> {
    let mut header: [u8; HEADER] = frame.get(..HEADER)?.try_into().ok()?;
    let ethertype = [header[12], header[13]];
    if ethertype == VLAN_8021Q {
        let tci = frame.get(HEADER..HEADER + 2)?;
        let inner_type: [u8; 2] = frame.get(HEADER + 2..HEADER + 4)?.try_into().ok()?;
        let packet = frame.get(HEADER + VLAN_TAG..)?;
        let version = packet.first()? >> 4;
        if !((inner_type == IPV4 && version == 4) || (inner_type == IPV6 && version == 6)) {
            return None;
        }
        header[12..14].copy_from_slice(&inner_type);
        let vlan = [VLAN_8021Q[0], VLAN_8021Q[1], tci[0], tci[1]];
        return Some((
            Link {
                adapter,
                header,
                vlan: Some(vlan),
                outbound: true,
            },
            packet,
        ));
    }
    let packet = &frame[HEADER..];
    let version = packet.first()? >> 4;
    ((ethertype == IPV4 && version == 4) || (ethertype == IPV6 && version == 6)).then_some((
        Link {
            adapter,
            header,
            vlan: None,
            outbound: true,
        },
        packet,
    ))
}

/// Compute the checksums of a packet. The stack leaves them to the adapter,
/// and a frame captured on its way there does not have them yet.
pub(crate) fn complete_checksums(packet: &mut [u8]) {
    let Some(&first) = packet.first() else {
        return;
    };
    if first >> 4 == 4 {
        let header = usize::from(first & 0x0f) * 4;
        if header < 20 || packet.len() < header {
            return;
        }
        packet[10..12].fill(0);
        let sum = nat::rfc1071_checksum(0, &packet[..header]);
        packet[10..12].copy_from_slice(&sum.to_be_bytes());
        // A fragment's transport checksum covers the whole datagram, which the
        // stack computed before cutting it up.
        if u16::from_be_bytes([packet[6], packet[7]]) & 0x3fff != 0 {
            return;
        }
    }
    nat::recalc_checksums(packet);
}

/// Write `packet` into `out` behind the header it needs. A packet turned back
/// to this machine arrives from where it was going: the addresses swap.
pub(crate) fn join(link: &Link, packet: &[u8], out: &mut [u8]) -> Option<usize> {
    let vlan_len = if link.vlan.is_some() { VLAN_TAG } else { 0 };
    let length = HEADER.checked_add(vlan_len)?.checked_add(packet.len())?;
    let out = out.get_mut(..length)?;
    out[..HEADER].copy_from_slice(&link.header);
    if !link.outbound {
        out[..6].copy_from_slice(&link.header[6..12]);
        out[6..12].copy_from_slice(&link.header[..6]);
    }
    let ethertype = match packet.first()? >> 4 {
        4 => &IPV4,
        6 => &IPV6,
        _ => return None,
    };
    if let Some(vlan) = link.vlan {
        out[12..16].copy_from_slice(&vlan);
        out[16..18].copy_from_slice(ethertype);
    } else {
        out[12..14].copy_from_slice(ethertype);
    }
    out[HEADER + vlan_len..].copy_from_slice(packet);
    Some(length)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame() -> Vec<u8> {
        let mut frame = vec![
            0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, // gateway
            0xbb, 0xbb, 0xbb, 0xbb, 0xbb, 0xbb, // this adapter
            0x08, 0x00,
        ];
        let reply = nat::build_udp_reply_packet(
            "192.0.2.10:50000".parse().unwrap(),
            "203.0.113.7:443".parse().unwrap(),
            b"hello",
        )
        .unwrap();
        frame.extend_from_slice(&reply);
        frame
    }

    #[test]
    fn a_packet_handed_back_swaps_the_hardware_addresses() {
        let frame = frame();
        let (header, packet) = split(&frame).unwrap();
        let mut link = Link {
            adapter: 1,
            header,
            vlan: None,
            outbound: true,
        };
        let mut out = [0u8; 1514];
        let len = join(&link, packet, &mut out).unwrap();
        assert_eq!(&out[..len], frame.as_slice());
        link.outbound = false;
        join(&link, packet, &mut out).unwrap();
        assert_eq!(out[..6], frame[6..12]);
        assert_eq!(out[6..12], frame[..6]);
    }

    #[test]
    fn redirecting_a_frame_points_it_at_the_local_relay() {
        let frame = frame();
        let (_, packet) = split(&frame).unwrap();
        let mut packet = packet.to_vec();
        nat::rewrite_outbound_to_relay(&mut packet, 41000).unwrap();
        let meta = nat::inspect_packet(&packet).unwrap();
        assert_eq!(meta.dst, "192.0.2.10:41000".parse().unwrap());
        assert_eq!(meta.src, "192.0.2.10:50000".parse().unwrap());
    }

    #[test]
    fn other_frames_and_oversized_packets_are_left_alone() {
        let mut arp = frame();
        arp[12..14].copy_from_slice(&[0x08, 0x06]);
        assert!(split(&arp).is_none());
        assert!(split(&arp[..10]).is_none());
        let link = Link::default();
        let mut out = [0u8; 1514];
        assert!(join(&link, &[0x45; 1501], &mut out).is_none());
    }

    #[test]
    fn checksums_left_to_the_adapter_are_filled_in() {
        let whole = frame()[HEADER..].to_vec();
        let mut partial = whole.clone();
        partial[10..12].fill(0);
        partial[26..28].fill(0xab);
        complete_checksums(&mut partial);
        assert_eq!(partial, whole);
        // Only the header of a fragment is this packet's own.
        partial[6] = 0x20;
        partial[26..28].fill(0xab);
        complete_checksums(&mut partial);
        assert_eq!(partial[26..28], [0xab, 0xab]);
    }

    #[test]
    fn single_tag_8021q_vlan_frames_round_trip_and_adjust_mtu() {
        let untagged = frame();
        let mut vlan_frame = Vec::with_capacity(untagged.len() + VLAN_TAG);
        vlan_frame.extend_from_slice(&untagged[..12]);
        vlan_frame.extend_from_slice(&[0x81, 0x00, 0x00, 0x64]); // VLAN ID 100
        vlan_frame.extend_from_slice(&untagged[12..]);

        let (mut link, packet) = split_link(7, &vlan_frame).expect("VLAN IPv4 frame must parse");
        assert_eq!(link.adapter, 7);
        assert_eq!(link.vlan, Some([0x81, 0x00, 0x00, 0x64]));
        assert_eq!(link.max_ip_mtu(), 1496);
        assert_eq!(packet, &untagged[HEADER..]);

        let mut out = [0u8; MAX_FRAME_LEN];
        let len = join(&link, packet, &mut out).unwrap();
        assert_eq!(&out[..len], vlan_frame.as_slice());

        // Returning frame swaps MACs while preserving the 802.1Q tag.
        link.outbound = false;
        let len_back = join(&link, packet, &mut out).unwrap();
        assert_eq!(len_back, vlan_frame.len());
        assert_eq!(&out[..6], &vlan_frame[6..12]);
        assert_eq!(&out[6..12], &vlan_frame[..6]);
        assert_eq!(&out[12..16], &[0x81, 0x00, 0x00, 0x64]);
        assert_eq!(&out[16..18], &IPV4);

        // Non-IP EtherType inside 802.1Q (ARP) stays untouched.
        let mut vlan_arp = vlan_frame.clone();
        vlan_arp[16..18].copy_from_slice(&[0x08, 0x06]);
        assert!(split_link(7, &vlan_arp).is_none());
    }
}
