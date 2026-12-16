//! `DIOCNATLOOK` on macOS `/dev/pf`: ask pf where a redirected connection was
//! originally going. The layout is Darwin's `struct pfioc_natlook` (84 bytes):
//! four 16-byte `pf_addr`, four 4-byte `pf_state_xport`, then `af`, `proto`,
//! `proto_variant` and `direction`.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

/// `_IOWR('D', 23, struct pfioc_natlook)`.
#[allow(dead_code)]
pub(crate) const DIOCNATLOOK: u64 = 0xC054_4417;
pub(crate) const LEN: usize = 84;
const SADDR: usize = 0;
const DADDR: usize = 16;
const RDADDR: usize = 48;
const SXPORT: usize = 64;
const DXPORT: usize = 68;
const RDXPORT: usize = 76;
const AF: usize = 80;
const PROTO: usize = 81;
const DIRECTION: usize = 83;
/// `PF_OUT`: the state was created on the way out of the app.
const PF_OUT: u8 = 2;
const IPPROTO_TCP: u8 = 6;
/// Darwin's address family numbers (`AF_INET6` differs from Linux).
pub(crate) const AF_INET: u8 = 2;
pub(crate) const AF_INET6: u8 = 30;

fn put_ip(buf: &mut [u8; LEN], at: usize, ip: IpAddr) {
    match ip {
        IpAddr::V4(v4) => buf[at..at + 4].copy_from_slice(&v4.octets()),
        IpAddr::V6(v6) => buf[at..at + 16].copy_from_slice(&v6.octets()),
    }
}

fn put_port(buf: &mut [u8; LEN], at: usize, port: u16) {
    buf[at..at + 2].copy_from_slice(&port.to_be_bytes());
}

/// The request for an accepted connection: `peer` is the app's socket,
/// `local` our listener address the connection arrived on.
pub(crate) fn request(peer: SocketAddr, local: SocketAddr) -> [u8; LEN] {
    let mut buf = [0u8; LEN];
    put_ip(&mut buf, SADDR, peer.ip());
    put_port(&mut buf, SXPORT, peer.port());
    put_ip(&mut buf, DADDR, local.ip());
    put_port(&mut buf, DXPORT, local.port());
    buf[AF] = if peer.is_ipv6() { AF_INET6 } else { AF_INET };
    buf[PROTO] = IPPROTO_TCP;
    buf[DIRECTION] = PF_OUT;
    buf
}

/// The original destination pf reported, or `None` when it is empty.
pub(crate) fn answer(buf: &[u8; LEN]) -> Option<SocketAddr> {
    let port = u16::from_be_bytes([buf[RDXPORT], buf[RDXPORT + 1]]);
    let raw = &buf[RDADDR..RDADDR + 16];
    let ip = if buf[AF] == AF_INET6 {
        IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(raw).ok()?))
    } else {
        IpAddr::V4(Ipv4Addr::new(raw[0], raw[1], raw[2], raw[3]))
    };
    (port != 0 && !ip.is_unspecified()).then_some(SocketAddr::new(ip, port))
}

/// Look the connection up through an open `/dev/pf` descriptor.
#[cfg(target_os = "macos")]
pub(crate) fn lookup(
    dev: std::os::fd::RawFd,
    peer: SocketAddr,
    local: SocketAddr,
) -> std::io::Result<SocketAddr> {
    let mut buf = request(peer, local);
    // SAFETY: `buf` is exactly the 84-byte struct the ioctl reads and writes.
    let rc = unsafe { libc::ioctl(dev, DIOCNATLOOK as libc::c_ulong, buf.as_mut_ptr()) };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    answer(&buf).ok_or_else(|| std::io::Error::other("pf 没有这条连接的重定向记录"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ioctl_number_matches_struct_size() {
        // _IOWR: direction bits, then the 13-bit size, group 'D', number 23.
        assert_eq!(
            DIOCNATLOOK,
            0xC000_0000 | ((LEN as u64) << 16) | (u64::from(b'D') << 8) | 23
        );
    }

    #[test]
    fn request_and_answer_round_trip_both_families() {
        let peer: SocketAddr = "192.168.1.20:51000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:4001".parse().unwrap();
        let mut buf = request(peer, local);
        assert_eq!(&buf[0..4], &[192, 168, 1, 20]);
        assert_eq!(&buf[64..66], &51000u16.to_be_bytes());
        assert_eq!(&buf[16..20], &[127, 0, 0, 1]);
        assert_eq!(&buf[80..84], &[AF_INET, 6, 0, 2]);
        assert_eq!(answer(&buf), None);
        buf[48..52].copy_from_slice(&[93, 184, 216, 34]);
        buf[76..78].copy_from_slice(&443u16.to_be_bytes());
        assert_eq!(answer(&buf), Some("93.184.216.34:443".parse().unwrap()));

        let peer6: SocketAddr = "[2001:db8::2]:50000".parse().unwrap();
        let mut buf = request(peer6, "[::1]:4002".parse().unwrap());
        assert_eq!(buf[80], AF_INET6);
        buf[48..64].copy_from_slice(&"2001:db8::1".parse::<Ipv6Addr>().unwrap().octets());
        buf[76..78].copy_from_slice(&80u16.to_be_bytes());
        assert_eq!(answer(&buf), Some("[2001:db8::1]:80".parse().unwrap()));
    }
}
