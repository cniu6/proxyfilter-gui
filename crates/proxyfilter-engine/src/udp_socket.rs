//! Shared UDP socket hardening, TCP keepalive, transient error classification,
//! and SOCKS5 UDP relay address validation helpers reused across all engines.

use anyhow::{anyhow, Context, Result};
use std::io::{self, ErrorKind};
use std::net::{IpAddr, SocketAddr};

#[cfg(any(windows, unix))]
const UDP_BUF_SIZES: [usize; 3] = [2 * 1024 * 1024, 1024 * 1024, 512 * 1024];
#[cfg(any(windows, unix))]
const TCP_KEEPALIVE_IDLE_SECS: u64 = 30;
#[cfg(any(windows, unix))]
const TCP_KEEPALIVE_INTERVAL_SECS: u64 = 10;
#[cfg(unix)]
const TCP_KEEPALIVE_RETRIES: libc::c_int = 3;

#[cfg(windows)]
fn disable_windows_udp_resets(raw: std::os::windows::io::RawSocket) {
    use windows_sys::Win32::Networking::WinSock::{
        WSAIoctl, SIO_UDP_CONNRESET, SIO_UDP_NETRESET, SOCKET,
    };

    // Disable ICMP-driven WSAECONNRESET (10054) and WSAENETRESET (10052) so one
    // unreachable peer cannot tear down a shared Full-Cone UDP socket.
    let disable: u32 = 0;
    for code in [SIO_UDP_CONNRESET, SIO_UDP_NETRESET] {
        let mut bytes_returned: u32 = 0;
        // SAFETY: `disable` lives across the synchronous ioctl and matches its byte size.
        unsafe {
            let _ = WSAIoctl(
                raw as SOCKET,
                code,
                (&raw const disable).cast(),
                std::mem::size_of::<u32>() as u32,
                std::ptr::null_mut(),
                0,
                &mut bytes_returned,
                std::ptr::null_mut(),
                None,
            );
        }
    }
}

#[cfg(windows)]
fn widen_windows_udp_buffers(sock_ref: socket2::SockRef<'_>) {
    for size in UDP_BUF_SIZES {
        if sock_ref.set_recv_buffer_size(size).is_ok() {
            break;
        }
    }
    for size in UDP_BUF_SIZES {
        if sock_ref.set_send_buffer_size(size).is_ok() {
            break;
        }
    }
}

#[cfg(unix)]
fn configure_unix_udp_fd(fd: std::os::fd::RawFd) {
    for opt in [libc::SO_RCVBUF, libc::SO_SNDBUF] {
        for size in UDP_BUF_SIZES {
            let val = size as libc::c_int;
            // SAFETY: `val` lives across the call and its length matches `c_int`.
            let rc = unsafe {
                libc::setsockopt(
                    fd,
                    libc::SOL_SOCKET,
                    opt,
                    (&raw const val).cast(),
                    std::mem::size_of::<libc::c_int>() as libc::socklen_t,
                )
            };
            if rc == 0 {
                break;
            }
        }
    }
}

/// Harden a Tokio UDP socket by disabling Windows ICMP reset errors and
/// widening OS receive/send buffers with safe fallback steps.
pub(crate) fn configure_udp_socket(sock: &tokio::net::UdpSocket) {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket;
        disable_windows_udp_resets(sock.as_raw_socket());
        widen_windows_udp_buffers(socket2::SockRef::from(sock));
    }
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        configure_unix_udp_fd(sock.as_raw_fd());
    }
    #[cfg(not(any(windows, unix)))]
    let _ = sock;
}

/// Harden a blocking `std::net::UdpSocket` by disabling Windows ICMP reset
/// errors and widening OS receive/send buffers with safe fallback steps.
pub(crate) fn configure_std_udp_socket(sock: &std::net::UdpSocket) {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket;
        disable_windows_udp_resets(sock.as_raw_socket());
        widen_windows_udp_buffers(socket2::SockRef::from(sock));
    }
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        configure_unix_udp_fd(sock.as_raw_fd());
    }
    #[cfg(not(any(windows, unix)))]
    let _ = sock;
}

/// Enable OS-level TCP keepalive probes (30s idle, 10s interval, 3 retries on
/// Unix) to keep idle SOCKS5 `UDP ASSOCIATE` control connections alive across
/// NAT devices and firewalls.
#[allow(dead_code)]
pub(crate) fn configure_tcp_keepalive(stream: &tokio::net::TcpStream) {
    #[cfg(windows)]
    {
        use std::time::Duration;
        let keepalive = socket2::TcpKeepalive::new()
            .with_time(Duration::from_secs(TCP_KEEPALIVE_IDLE_SECS))
            .with_interval(Duration::from_secs(TCP_KEEPALIVE_INTERVAL_SECS));
        let _ = socket2::SockRef::from(stream).set_tcp_keepalive(&keepalive);
    }
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        let fd = stream.as_raw_fd();
        let enable: libc::c_int = 1;
        let idle = TCP_KEEPALIVE_IDLE_SECS as libc::c_int;
        let interval = TCP_KEEPALIVE_INTERVAL_SECS as libc::c_int;
        let retries = TCP_KEEPALIVE_RETRIES;
        // SAFETY: scalar `c_int` option values live across each `setsockopt` call.
        unsafe {
            let _ = libc::setsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_KEEPALIVE,
                (&raw const enable).cast(),
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            );
            #[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd"))]
            let _ = libc::setsockopt(
                fd,
                libc::IPPROTO_TCP,
                libc::TCP_KEEPIDLE,
                (&raw const idle).cast(),
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            );
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            let _ = libc::setsockopt(
                fd,
                libc::IPPROTO_TCP,
                libc::TCP_KEEPALIVE,
                (&raw const idle).cast(),
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            );
            let _ = libc::setsockopt(
                fd,
                libc::IPPROTO_TCP,
                libc::TCP_KEEPINTVL,
                (&raw const interval).cast(),
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            );
            let _ = libc::setsockopt(
                fd,
                libc::IPPROTO_TCP,
                libc::TCP_KEEPCNT,
                (&raw const retries).cast(),
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            );
        }
    }
    #[cfg(not(any(windows, unix)))]
    let _ = stream;
}

/// Return `true` when a UDP send/recv error is a per-packet transient condition
/// that must not tear down the whole session or listener.
pub(crate) fn is_transient_udp_error(err: &io::Error) -> bool {
    if matches!(
        err.kind(),
        ErrorKind::WouldBlock
            | ErrorKind::Interrupted
            | ErrorKind::ConnectionReset
            | ErrorKind::HostUnreachable
            | ErrorKind::NetworkUnreachable
    ) {
        return true;
    }
    let Some(code) = err.raw_os_error() else {
        return false;
    };
    #[cfg(windows)]
    {
        matches!(
            code,
            10054 // WSAECONNRESET
                | 10052 // WSAENETRESET
                | 10040 // WSAEMSGSIZE
                | 10035 // WSAEWOULDBLOCK
                | 10051 // WSAENETUNREACH
                | 10065 // WSAEHOSTUNREACH
                | 10055 // WSAENOBUFS
                | 10013 // WSAEACCES
        )
    }
    #[cfg(unix)]
    {
        matches!(
            code,
            libc::EMSGSIZE | libc::ENOBUFS | libc::EHOSTUNREACH | libc::ENETUNREACH
        )
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = code;
        false
    }
}

/// Return `true` when a transient UDP error should pause briefly before
/// retrying so a persistent socket error cannot spin a tight loop.
pub(crate) fn transient_udp_error_needs_backoff(err: &io::Error) -> bool {
    !matches!(
        err.kind(),
        ErrorKind::WouldBlock | ErrorKind::Interrupted | ErrorKind::ConnectionReset
    )
}

/// Return `true` when `err` indicates a datagram exceeded the socket or path MTU.
#[allow(dead_code)]
pub(crate) fn is_msg_too_long(err: &io::Error) -> bool {
    #[cfg(windows)]
    {
        err.raw_os_error() == Some(10040)
    }
    #[cfg(unix)]
    {
        err.raw_os_error() == Some(libc::EMSGSIZE)
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = err;
        false
    }
}

/// Return `true` when `ip` (after IPv4-mapped canonicalization) is not a global
/// unicast address (private, loopback, link-local, unspecified, multicast,
/// broadcast, CGNAT `100.64.0.0/10`, or IPv6 ULA/link-local).
pub(crate) fn is_non_global_unicast(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            let is_cgnat = a == 100 && (64..=127).contains(&b);
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
                || is_cgnat
        }
        IpAddr::V6(v6) => {
            let seg0 = v6.segments()[0];
            let is_ula = (seg0 & 0xfe00) == 0xfc00;
            let is_link_local = (seg0 & 0xffc0) == 0xfe80;
            v6.is_loopback() || v6.is_unspecified() || v6.is_multicast() || is_ula || is_link_local
        }
    }
}

/// Return the wildcard bind host (`0.0.0.0` or `::`) to advertise in a SOCKS5
/// `UDP ASSOCIATE` request for the control connection peer `hop` (paired with port `0`).
#[allow(dead_code)]
pub(crate) fn socks5_udp_associate_zero(hop: SocketAddr) -> &'static str {
    if hop.ip().to_canonical().is_ipv6() {
        "::"
    } else {
        "0.0.0.0"
    }
}

fn strip_brackets(host: &str) -> &str {
    host.strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host)
}

/// Validate a SOCKS5 `UDP ASSOCIATE` `BND.ADDR` against the configured node
/// host and resolved TCP peer IP `hop`.
///
/// Supports cloud 1:1 NAT and container deployments where a public proxy server
/// reports an internal/private/CGNAT/link-local/loopback/ULA address (or a LAN
/// host container reports loopback) by falling back safely to `hop` instead of
/// dialing that internal address, while still rejecting domain names and
/// cross-host redirections.
#[allow(dead_code)]
pub(crate) fn resolve_socks5_relay_host(bnd: &str, node_host: &str, hop: IpAddr) -> Result<IpAddr> {
    let bnd = strip_brackets(bnd);
    let node_host = strip_brackets(node_host);
    let hop = hop.to_canonical();
    if !bnd.is_empty() && bnd.eq_ignore_ascii_case(node_host) {
        return Ok(hop);
    }
    let ip = bnd
        .parse::<IpAddr>()
        .context("SOCKS5 UDP 中继主机无效")?
        .to_canonical();
    if ip.is_unspecified() || ip == hop {
        return Ok(hop);
    }
    // Cloud 1:1 NAT / container fallback: never dial internal addresses from a
    // public hop, and keep LAN/private host containers on `hop`.
    if !is_non_global_unicast(hop) && is_non_global_unicast(ip) {
        return Ok(hop);
    }
    if is_non_global_unicast(hop) && ip.is_loopback() {
        return Ok(hop);
    }
    Err(anyhow!("SOCKS5 UDP 中继不匹配"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    #[test]
    fn configure_std_udp_socket_succeeds_and_widens_buffers() {
        let sock = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        configure_std_udp_socket(&sock);
        #[cfg(windows)]
        {
            let sock_ref = socket2::SockRef::from(&sock);
            assert!(sock_ref.recv_buffer_size().unwrap() >= 512 * 1024);
            assert!(sock_ref.send_buffer_size().unwrap() >= 512 * 1024);
        }
    }

    #[tokio::test]
    async fn configure_udp_socket_and_tcp_keepalive_succeed_on_loopback() {
        let udp = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        configure_udp_socket(&udp);
        #[cfg(windows)]
        {
            let sock_ref = socket2::SockRef::from(&udp);
            assert!(sock_ref.recv_buffer_size().unwrap() >= 512 * 1024);
            assert!(sock_ref.send_buffer_size().unwrap() >= 512 * 1024);
        }

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (client, _server) =
            tokio::try_join!(tokio::net::TcpStream::connect(addr), listener.accept()).unwrap();
        configure_tcp_keepalive(&client);
        #[cfg(windows)]
        assert!(socket2::SockRef::from(&client).keepalive().unwrap());
    }

    #[test]
    fn transient_udp_error_and_msg_too_long_classification() {
        for kind in [
            ErrorKind::WouldBlock,
            ErrorKind::Interrupted,
            ErrorKind::ConnectionReset,
            ErrorKind::HostUnreachable,
            ErrorKind::NetworkUnreachable,
        ] {
            assert!(is_transient_udp_error(&io::Error::from(kind)), "{kind:?}");
        }
        assert!(!is_transient_udp_error(&io::Error::from(
            ErrorKind::InvalidInput
        )));
        assert!(!is_transient_udp_error(&io::Error::from(
            ErrorKind::UnexpectedEof
        )));
        assert!(!is_msg_too_long(&io::Error::from(ErrorKind::InvalidInput)));

        #[cfg(windows)]
        {
            for code in [10054, 10052, 10040, 10035, 10051, 10065, 10055, 10013] {
                assert!(
                    is_transient_udp_error(&io::Error::from_raw_os_error(code)),
                    "code {code}"
                );
            }
            assert!(is_msg_too_long(&io::Error::from_raw_os_error(10040)));
            assert!(!is_msg_too_long(&io::Error::from_raw_os_error(10054)));
        }
        #[cfg(unix)]
        {
            for code in [
                libc::EMSGSIZE,
                libc::ENOBUFS,
                libc::EHOSTUNREACH,
                libc::ENETUNREACH,
            ] {
                assert!(
                    is_transient_udp_error(&io::Error::from_raw_os_error(code)),
                    "code {code}"
                );
            }
            assert!(is_msg_too_long(&io::Error::from_raw_os_error(
                libc::EMSGSIZE
            )));
            assert!(!is_msg_too_long(&io::Error::from_raw_os_error(
                libc::ENOBUFS
            )));
        }
    }

    #[test]
    fn non_global_unicast_covers_special_ranges_and_cgnat() {
        for addr in [
            "10.0.0.1",
            "172.16.0.1",
            "172.31.255.254",
            "192.168.1.1",
            "127.0.0.1",
            "169.254.169.254",
            "0.0.0.0",
            "224.0.0.1",
            "255.255.255.255",
            "100.64.0.1",
            "100.127.255.254",
            "::ffff:10.0.0.1",
            "::ffff:100.64.0.1",
            "::1",
            "::",
            "ff02::1",
            "fc00::1",
            "fd12:3456::1",
            "fe80::1",
        ] {
            assert!(
                is_non_global_unicast(addr.parse().unwrap()),
                "{addr} must be non-global"
            );
        }
        for addr in [
            "1.1.1.1",
            "8.138.85.130",
            "100.63.255.255",
            "100.128.0.0",
            "::ffff:8.8.8.8",
            "2001:4860:4860::8888",
            "2606:4700:4700::1111",
        ] {
            assert!(
                !is_non_global_unicast(addr.parse().unwrap()),
                "{addr} must be global"
            );
        }
    }

    #[test]
    fn socks5_udp_associate_zero_matches_canonical_family() {
        assert_eq!(
            socks5_udp_associate_zero(SocketAddr::from((Ipv4Addr::LOCALHOST, 1080))),
            "0.0.0.0"
        );
        assert_eq!(
            socks5_udp_associate_zero(SocketAddr::from((
                Ipv4Addr::new(8, 8, 8, 8).to_ipv6_mapped(),
                1080
            ))),
            "0.0.0.0"
        );
        assert_eq!(
            socks5_udp_associate_zero(SocketAddr::from((Ipv6Addr::LOCALHOST, 1080))),
            "::"
        );
    }

    #[test]
    fn resolve_socks5_relay_host_supports_cloud_nat_and_blocks_ssrf() {
        let local: IpAddr = "127.0.0.1".parse().unwrap();
        let lan: IpAddr = "192.168.1.10".parse().unwrap();
        let public: IpAddr = "8.138.85.130".parse().unwrap();
        let public_v6: IpAddr = "2001:4860:4860::8888".parse().unwrap();

        // Exact, unspecified, bracketed IPv6, and matching node hostname.
        assert_eq!(
            resolve_socks5_relay_host("127.0.0.1", "127.0.0.1", local).unwrap(),
            local
        );
        assert_eq!(
            resolve_socks5_relay_host("0.0.0.0", "127.0.0.1", local).unwrap(),
            local
        );
        assert_eq!(
            resolve_socks5_relay_host("::", "127.0.0.1", local).unwrap(),
            local
        );
        assert_eq!(
            resolve_socks5_relay_host(
                "[2001:4860:4860::8888]",
                "[2001:4860:4860::8888]",
                public_v6
            )
            .unwrap(),
            public_v6
        );
        assert_eq!(
            resolve_socks5_relay_host("PROXY.LOCAL", "proxy.local", local).unwrap(),
            local
        );
        assert_eq!(
            resolve_socks5_relay_host("::ffff:8.138.85.130", "8.138.85.130", public).unwrap(),
            public
        );

        // Cloud 1:1 NAT / container private/CGNAT/loopback/link-local/ULA fallback to public hop.
        for bnd in [
            "10.0.0.2",
            "172.16.10.5",
            "192.168.1.100",
            "100.64.0.9",
            "127.0.0.1",
            "169.254.169.254",
            "fd00::1",
            "fe80::1",
            "::1",
        ] {
            assert_eq!(
                resolve_socks5_relay_host(bnd, "node.example", public).unwrap(),
                public,
                "public hop with cloud NAT bnd {bnd}"
            );
        }

        // LAN/private host container returning loopback stays on hop.
        assert_eq!(
            resolve_socks5_relay_host("127.0.0.1", "192.168.1.10", lan).unwrap(),
            lan
        );
        assert_eq!(
            resolve_socks5_relay_host("[::1]", "192.168.1.10", lan).unwrap(),
            lan
        );

        // Cross-host redirects and unverified domain names must fail closed.
        for (bnd, node_host, hop) in [
            ("198.51.100.9", "127.0.0.1", local),
            ("1.2.3.4", "8.138.85.130", public),
            ("10.0.0.5", "192.168.1.10", lan),
        ] {
            let err = resolve_socks5_relay_host(bnd, node_host, hop).unwrap_err();
            assert!(
                err.to_string().contains("SOCKS5 UDP 中继不匹配"),
                "unexpected error for {bnd}: {err}"
            );
        }
        assert!(resolve_socks5_relay_host("evil.example", "8.138.85.130", public).is_err());
        assert!(resolve_socks5_relay_host("", "", public).is_err());
    }

    #[test]
    fn transient_udp_backoff_skips_fast_retry_kinds_only() {
        for kind in [
            ErrorKind::WouldBlock,
            ErrorKind::Interrupted,
            ErrorKind::ConnectionReset,
        ] {
            assert!(!transient_udp_error_needs_backoff(&io::Error::from(kind)));
        }
        assert!(transient_udp_error_needs_backoff(&io::Error::from(
            ErrorKind::HostUnreachable
        )));
        assert!(transient_udp_error_needs_backoff(&io::Error::from(
            ErrorKind::NetworkUnreachable
        )));
    }
}
