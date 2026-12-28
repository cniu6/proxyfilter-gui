//! Ethernet framing around the IP packets the NAT works on.

pub(crate) const HEADER: usize = 14;
const IPV4: [u8; 2] = [0x08, 0x00];
const IPV6: [u8; 2] = [0x86, 0xdd];

/// The adapter a packet was seen on and the Ethernet header it left with.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Link {
    pub adapter: usize,
    pub header: [u8; HEADER],
    /// Still going out to the network; cleared to hand it back to this machine.
    pub outbound: bool,
}

/// The header and IP packet of an Ethernet frame; `None` for anything else,
/// which is passed on as it came.
pub(crate) fn split(frame: &[u8]) -> Option<([u8; HEADER], &[u8])> {
    let header: [u8; HEADER] = frame.get(..HEADER)?.try_into().ok()?;
    let ethertype = [header[12], header[13]];
    let packet = &frame[HEADER..];
    let version = packet.first()? >> 4;
    ((ethertype == IPV4 && version == 4) || (ethertype == IPV6 && version == 6))
        .then_some((header, packet))
}

/// Write `packet` into `out` behind the header it needs. A packet turned back
/// to this machine arrives from where it was going: the addresses swap.
pub(crate) fn join(link: &Link, packet: &[u8], out: &mut [u8]) -> Option<usize> {
    let length = HEADER.checked_add(packet.len())?;
    let out = out.get_mut(..length)?;
    out[..HEADER].copy_from_slice(&link.header);
    if !link.outbound {
        out[..6].copy_from_slice(&link.header[6..12]);
        out[6..12].copy_from_slice(&link.header[..6]);
    }
    out[12..14].copy_from_slice(match packet.first()? >> 4 {
        4 => &IPV4,
        6 => &IPV6,
        _ => return None,
    });
    out[HEADER..].copy_from_slice(packet);
    Some(length)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windivert_engine::nat;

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
}
