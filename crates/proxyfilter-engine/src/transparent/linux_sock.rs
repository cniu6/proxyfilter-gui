//! Linux socket options for redirect engines: the original destination of a
//! NAT-redirected TCP connection, transparent (TPROXY) UDP sockets and the
//! per-datagram addresses carried in `recvmsg` control messages.

use std::io;
use std::mem::{size_of, zeroed};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

mod msg;
pub(crate) use msg::{recv, send_from};

const SO_ORIGINAL_DST: libc::c_int = 80;
const IP6T_SO_ORIGINAL_DST: libc::c_int = 80;
const IP_TRANSPARENT: libc::c_int = 19;
const IP_RECVORIGDSTADDR: libc::c_int = 20;
const IPV6_TRANSPARENT: libc::c_int = 75;
const IPV6_RECVORIGDSTADDR: libc::c_int = 74;

fn check(rc: libc::c_int) -> io::Result<libc::c_int> {
    if rc < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(rc)
    }
}

fn set_int(fd: RawFd, level: libc::c_int, name: libc::c_int, value: libc::c_int) -> io::Result<()> {
    // SAFETY: `value` outlives the call and the length matches its type.
    check(unsafe {
        libc::setsockopt(
            fd,
            level,
            name,
            (&value as *const libc::c_int).cast(),
            size_of::<libc::c_int>() as libc::socklen_t,
        )
    })
    .map(|_| ())
}

/// Encode a socket address for the C socket calls.
pub(crate) fn to_sockaddr(addr: SocketAddr) -> (libc::sockaddr_storage, libc::socklen_t) {
    // SAFETY: an all-zero sockaddr_storage is a valid value.
    let mut storage: libc::sockaddr_storage = unsafe { zeroed() };
    let len = match addr {
        SocketAddr::V4(v4) => {
            let sin = libc::sockaddr_in {
                sin_family: libc::AF_INET as libc::sa_family_t,
                sin_port: v4.port().to_be(),
                sin_addr: libc::in_addr {
                    s_addr: u32::from_ne_bytes(v4.ip().octets()),
                },
                sin_zero: [0; 8],
            };
            // SAFETY: sockaddr_storage is large and aligned enough for sockaddr_in.
            unsafe { std::ptr::write((&mut storage as *mut libc::sockaddr_storage).cast(), sin) };
            size_of::<libc::sockaddr_in>()
        }
        SocketAddr::V6(v6) => {
            let sin6 = libc::sockaddr_in6 {
                sin6_family: libc::AF_INET6 as libc::sa_family_t,
                sin6_port: v6.port().to_be(),
                sin6_flowinfo: v6.flowinfo(),
                sin6_addr: libc::in6_addr {
                    s6_addr: v6.ip().octets(),
                },
                sin6_scope_id: v6.scope_id(),
            };
            // SAFETY: sockaddr_storage is large and aligned enough for sockaddr_in6.
            unsafe { std::ptr::write((&mut storage as *mut libc::sockaddr_storage).cast(), sin6) };
            size_of::<libc::sockaddr_in6>()
        }
    };
    (storage, len as libc::socklen_t)
}

/// Decode a C socket address of either family.
pub(crate) fn from_sockaddr(ptr: *const libc::sockaddr, len: usize) -> Option<SocketAddr> {
    if ptr.is_null() || len < size_of::<libc::sa_family_t>() {
        return None;
    }
    // SAFETY: callers pass a buffer of at least `len` readable bytes; the reads
    // below are unaligned-safe and bounded by the family's struct size.
    unsafe {
        match (*ptr).sa_family as libc::c_int {
            libc::AF_INET if len >= size_of::<libc::sockaddr_in>() => {
                let sin: libc::sockaddr_in = std::ptr::read_unaligned(ptr.cast());
                let ip = Ipv4Addr::from(sin.sin_addr.s_addr.to_ne_bytes());
                Some(SocketAddr::V4(SocketAddrV4::new(
                    ip,
                    u16::from_be(sin.sin_port),
                )))
            }
            libc::AF_INET6 if len >= size_of::<libc::sockaddr_in6>() => {
                let sin6: libc::sockaddr_in6 = std::ptr::read_unaligned(ptr.cast());
                Some(SocketAddr::V6(SocketAddrV6::new(
                    Ipv6Addr::from(sin6.sin6_addr.s6_addr),
                    u16::from_be(sin6.sin6_port),
                    sin6.sin6_flowinfo,
                    sin6.sin6_scope_id,
                )))
            }
            _ => None,
        }
    }
}

/// The destination of a connection before an nftables/iptables `redirect`.
/// Fails for connections that were not translated.
pub(crate) fn original_dst(fd: RawFd, v6: bool) -> io::Result<SocketAddr> {
    // SAFETY: an all-zero sockaddr_storage is valid; the kernel writes at most `len` bytes.
    let mut storage: libc::sockaddr_storage = unsafe { zeroed() };
    let mut len = size_of::<libc::sockaddr_storage>() as libc::socklen_t;
    let (level, name) = if v6 {
        (libc::SOL_IPV6, IP6T_SO_ORIGINAL_DST)
    } else {
        (libc::SOL_IP, SO_ORIGINAL_DST)
    };
    check(unsafe {
        libc::getsockopt(
            fd,
            level,
            name,
            (&mut storage as *mut libc::sockaddr_storage).cast(),
            &mut len,
        )
    })?;
    let dst = from_sockaddr(
        (&storage as *const libc::sockaddr_storage).cast(),
        len as usize,
    )
    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "original destination"))?;
    // With conntrack loaded (Docker, other firewalls) the kernel answers even
    // for a connection nobody redirected, naming this socket's own address.
    // Relaying that would dial ourselves, so it counts as not redirected.
    if Some(dst) == local_addr(fd) {
        return Err(io::Error::new(io::ErrorKind::NotFound, "not redirected"));
    }
    Ok(dst)
}

fn local_addr(fd: RawFd) -> Option<SocketAddr> {
    // SAFETY: as above; getsockname writes at most `len` bytes.
    let mut storage: libc::sockaddr_storage = unsafe { zeroed() };
    let mut len = size_of::<libc::sockaddr_storage>() as libc::socklen_t;
    check(unsafe {
        libc::getsockname(
            fd,
            (&mut storage as *mut libc::sockaddr_storage).cast(),
            &mut len,
        )
    })
    .ok()?;
    from_sockaddr(
        (&storage as *const libc::sockaddr_storage).cast(),
        len as usize,
    )
}

fn new_udp(family: libc::c_int) -> io::Result<OwnedFd> {
    // SAFETY: plain socket(2) call; ownership of the new descriptor moves into OwnedFd.
    let fd = check(unsafe {
        libc::socket(
            family,
            libc::SOCK_DGRAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            0,
        )
    })?;
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn bind(fd: RawFd, addr: SocketAddr) -> io::Result<()> {
    let (storage, len) = to_sockaddr(addr);
    // SAFETY: `storage` holds a valid address of `len` bytes.
    check(unsafe { libc::bind(fd, (&storage as *const libc::sockaddr_storage).cast(), len) })
        .map(|_| ())
}

fn transparent(fd: RawFd, v6: bool) -> io::Result<()> {
    if v6 {
        set_int(fd, libc::SOL_IPV6, IPV6_TRANSPARENT, 1)
    } else {
        set_int(fd, libc::SOL_IP, IP_TRANSPARENT, 1)
    }
}

/// A UDP socket that receives TPROXY-diverted datagrams and reports each one's
/// original destination.
pub(crate) fn tproxy_listener(bind_to: SocketAddr) -> io::Result<std::net::UdpSocket> {
    let v6 = bind_to.is_ipv6();
    let fd = new_udp(if v6 { libc::AF_INET6 } else { libc::AF_INET })?;
    let raw = fd.as_raw_fd();
    set_int(raw, libc::SOL_SOCKET, libc::SO_REUSEADDR, 1)?;
    transparent(raw, v6)?;
    if v6 {
        set_int(raw, libc::SOL_IPV6, libc::IPV6_V6ONLY, 1)?;
        set_int(raw, libc::SOL_IPV6, IPV6_RECVORIGDSTADDR, 1)?;
    } else {
        set_int(raw, libc::SOL_IP, IP_RECVORIGDSTADDR, 1)?;
    }
    bind(raw, bind_to)?;
    Ok(std::net::UdpSocket::from(fd))
}

/// The wildcard address of one family; IPv6 sockets take only IPv6.
fn wildcard(raw: RawFd, v6: bool, port: u16) -> io::Result<SocketAddr> {
    if v6 {
        set_int(raw, libc::SOL_IPV6, libc::IPV6_V6ONLY, 1)?;
        Ok(SocketAddr::new(Ipv6Addr::UNSPECIFIED.into(), port))
    } else {
        Ok(SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), port))
    }
}

/// A TCP listener on the wildcard address of one interface, so it accepts
/// connections to any address there (every 127.0.0.0/8 address on `lo`, and
/// every address of a local IPv6 route on it).
pub(crate) fn device_tcp_listener(
    port: u16,
    device: &str,
    v6: bool,
) -> io::Result<std::net::TcpListener> {
    let family = if v6 { libc::AF_INET6 } else { libc::AF_INET };
    // SAFETY: plain socket creation; the descriptor is owned right away.
    let fd = unsafe {
        OwnedFd::from_raw_fd(check(libc::socket(
            family,
            libc::SOCK_STREAM | libc::SOCK_CLOEXEC,
            0,
        ))?)
    };
    let raw = fd.as_raw_fd();
    set_int(raw, libc::SOL_SOCKET, libc::SO_REUSEADDR, 1)?;
    bind_device(raw, device)?;
    bind(raw, wildcard(raw, v6, port)?)?;
    // SAFETY: listen on a socket we own.
    check(unsafe { libc::listen(raw, 1024) })?;
    Ok(std::net::TcpListener::from(fd))
}

fn bind_device(raw: RawFd, device: &str) -> io::Result<()> {
    let name = std::ffi::CString::new(device)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "device name"))?;
    // SAFETY: the name buffer outlives the call; its length includes the NUL.
    check(unsafe {
        libc::setsockopt(
            raw,
            libc::SOL_SOCKET,
            libc::SO_BINDTODEVICE,
            name.as_ptr().cast(),
            name.as_bytes_with_nul().len() as libc::socklen_t,
        )
    })?;
    Ok(())
}

/// A UDP socket bound to the wildcard address of one interface that reports the
/// local address each datagram was sent to (`IP_PKTINFO` / `IPV6_RECVPKTINFO`).
/// The IPv6 socket may also send from addresses a local route gives `lo`
/// but no interface holds, which needs `IPV6_TRANSPARENT`.
pub(crate) fn pktinfo_listener(
    port: u16,
    device: &str,
    v6: bool,
) -> io::Result<std::net::UdpSocket> {
    let fd = new_udp(if v6 { libc::AF_INET6 } else { libc::AF_INET })?;
    let raw = fd.as_raw_fd();
    bind_device(raw, device)?;
    if v6 {
        set_int(raw, libc::SOL_IPV6, libc::IPV6_RECVPKTINFO, 1)?;
        transparent(raw, true)?;
    } else {
        set_int(raw, libc::SOL_IP, libc::IP_PKTINFO, 1)?;
    }
    bind(raw, wildcard(raw, v6, port)?)?;
    Ok(std::net::UdpSocket::from(fd))
}

/// A socket that sends replies which appear to come from `from`, the app's
/// original destination. `mark` keeps them out of our own redirect rules.
pub(crate) fn spoofed_sender(from: SocketAddr, mark: u32) -> io::Result<std::net::UdpSocket> {
    let v6 = from.is_ipv6();
    let fd = new_udp(if v6 { libc::AF_INET6 } else { libc::AF_INET })?;
    let raw = fd.as_raw_fd();
    set_int(raw, libc::SOL_SOCKET, libc::SO_REUSEADDR, 1)?;
    transparent(raw, v6)?;
    if v6 {
        set_int(raw, libc::SOL_IPV6, libc::IPV6_V6ONLY, 1)?;
    }
    if mark != 0 {
        set_int(raw, libc::SOL_SOCKET, libc::SO_MARK, mark as libc::c_int)?;
    }
    bind(raw, from)?;
    Ok(std::net::UdpSocket::from(fd))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sockaddr_round_trips_both_families() {
        for addr in [
            "203.0.113.5:443".parse::<SocketAddr>().unwrap(),
            "[2001:db8::7]:53".parse().unwrap(),
        ] {
            let (storage, len) = to_sockaddr(addr);
            let back = from_sockaddr(
                (&storage as *const libc::sockaddr_storage).cast(),
                len as usize,
            );
            assert_eq!(back, Some(addr));
        }
        assert_eq!(from_sockaddr(std::ptr::null(), 16), None);
    }

    #[test]
    fn untranslated_connection_has_no_original_destination() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (server, _) = listener.accept().unwrap();
        assert!(original_dst(server.as_raw_fd(), false).is_err());
        drop(client);
    }

    #[test]
    fn pktinfo_reports_the_loopback_alias_a_datagram_was_sent_to() {
        let listener = pktinfo_listener(0, "lo", false).unwrap();
        let port = listener.local_addr().unwrap().port();
        let client = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        client.send_to(b"hi", ("127.9.8.7", port)).unwrap();
        let mut buf = [0u8; 16];
        let got = loop {
            match recv(listener.as_raw_fd(), &mut buf) {
                Ok(got) => break got,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(5))
                }
                Err(e) => panic!("{e}"),
            }
        };
        assert_eq!(&buf[..got.len], b"hi");
        assert_eq!(got.local_ip, Some("127.9.8.7".parse().unwrap()));
        // The reply leaves from the alias, so a connected client accepts it.
        let connected = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        connected.connect(("127.9.8.7", port)).unwrap();
        connected.send(b"x").unwrap();
        let from = loop {
            match recv(listener.as_raw_fd(), &mut buf) {
                Ok(got) => break got.src,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(5))
                }
                Err(e) => panic!("{e}"),
            }
        };
        send_from(
            listener.as_raw_fd(),
            b"ok",
            from,
            "127.9.8.7".parse().unwrap(),
        )
        .unwrap();
        connected
            .set_read_timeout(Some(std::time::Duration::from_secs(2)))
            .unwrap();
        let n = connected.recv(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"ok");
    }

    #[test]
    fn ipv6_pktinfo_reports_and_answers_from_the_local_address() {
        // The IPv6 socket needs IPV6_TRANSPARENT (root) and a kernel with IPv6.
        let Ok(listener) = pktinfo_listener(0, "lo", true) else {
            eprintln!("skipped: no IPv6 or no privileges");
            return;
        };
        let port = listener.local_addr().unwrap().port();
        let client = std::net::UdpSocket::bind("[::1]:0").unwrap();
        client.connect(("::1", port)).unwrap();
        client.send(b"v6").unwrap();
        let mut buf = [0u8; 16];
        let got = loop {
            match recv(listener.as_raw_fd(), &mut buf) {
                Ok(got) => break got,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(5))
                }
                Err(e) => panic!("{e}"),
            }
        };
        assert_eq!(&buf[..got.len], b"v6");
        assert_eq!(got.local_ip, Some("::1".parse().unwrap()));
        send_from(listener.as_raw_fd(), b"ok", got.src, "::1".parse().unwrap()).unwrap();
        client
            .set_read_timeout(Some(std::time::Duration::from_secs(2)))
            .unwrap();
        let n = client.recv(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"ok");
    }
}
