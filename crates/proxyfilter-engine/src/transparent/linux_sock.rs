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

/// A TCP listener for TPROXY-diverted connections: each accepted socket's local
/// address is the destination the client asked for.
pub(crate) fn tproxy_tcp_listener(bind_to: SocketAddr) -> io::Result<std::net::TcpListener> {
    let v6 = bind_to.is_ipv6();
    let family = if v6 { libc::AF_INET6 } else { libc::AF_INET };
    // SAFETY: plain socket creation; ownership moves immediately into `OwnedFd`.
    let fd = unsafe {
        OwnedFd::from_raw_fd(check(libc::socket(
            family,
            libc::SOCK_STREAM | libc::SOCK_CLOEXEC,
            0,
        ))?)
    };
    let raw = fd.as_raw_fd();
    set_int(raw, libc::SOL_SOCKET, libc::SO_REUSEADDR, 1)?;
    transparent(raw, v6)?;
    if v6 {
        set_int(raw, libc::SOL_IPV6, libc::IPV6_V6ONLY, 1)?;
    }
    bind(raw, bind_to)?;
    // SAFETY: listen on a socket we own.
    check(unsafe { libc::listen(raw, 1024) })?;
    Ok(std::net::TcpListener::from(fd))
}

/// A TCP listener on the wildcard address of one interface, so it accepts
/// connections to any address there (every 127.0.0.0/8 address on `lo`).
pub(crate) fn device_tcp_listener(port: u16, device: &str) -> io::Result<std::net::TcpListener> {
    // SAFETY: plain socket creation; the descriptor is owned right away.
    let fd = unsafe {
        OwnedFd::from_raw_fd(check(libc::socket(
            libc::AF_INET,
            libc::SOCK_STREAM | libc::SOCK_CLOEXEC,
            0,
        ))?)
    };
    let raw = fd.as_raw_fd();
    set_int(raw, libc::SOL_SOCKET, libc::SO_REUSEADDR, 1)?;
    bind_device(raw, device)?;
    bind(raw, SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), port))?;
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
/// local address each datagram was sent to (`IP_PKTINFO`).
pub(crate) fn pktinfo_listener(port: u16, device: &str) -> io::Result<std::net::UdpSocket> {
    let fd = new_udp(libc::AF_INET)?;
    let raw = fd.as_raw_fd();
    bind_device(raw, device)?;
    set_int(raw, libc::SOL_IP, libc::IP_PKTINFO, 1)?;
    bind(raw, SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), port))?;
    Ok(std::net::UdpSocket::from(fd))
}

/// An IPv6-only TCP listener on the wildcard address of `device`, accepting
/// connections routed to any local IPv6 slot address on `lo`.
pub(crate) fn device_tcp_listener_v6(port: u16, device: &str) -> io::Result<std::net::TcpListener> {
    // SAFETY: plain socket creation; ownership moves immediately into `OwnedFd`.
    let fd = unsafe {
        OwnedFd::from_raw_fd(check(libc::socket(
            libc::AF_INET6,
            libc::SOCK_STREAM | libc::SOCK_CLOEXEC,
            0,
        ))?)
    };
    let raw = fd.as_raw_fd();
    set_int(raw, libc::SOL_SOCKET, libc::SO_REUSEADDR, 1)?;
    set_int(raw, libc::SOL_IPV6, libc::IPV6_V6ONLY, 1)?;
    bind_device(raw, device)?;
    bind(raw, SocketAddr::new(Ipv6Addr::UNSPECIFIED.into(), port))?;
    // SAFETY: listen on a socket we own.
    check(unsafe { libc::listen(raw, 1024) })?;
    Ok(std::net::TcpListener::from(fd))
}

/// An IPv6-only UDP socket bound to `device` that reports each datagram's local
/// slot address (`IPV6_RECVPKTINFO`) and replies from it (`IPV6_TRANSPARENT`).
pub(crate) fn pktinfo_listener_v6(port: u16, device: &str) -> io::Result<std::net::UdpSocket> {
    let fd = new_udp(libc::AF_INET6)?;
    let raw = fd.as_raw_fd();
    bind_device(raw, device)?;
    set_int(raw, libc::SOL_IPV6, libc::IPV6_V6ONLY, 1)?;
    set_int(raw, libc::SOL_IPV6, libc::IPV6_RECVPKTINFO, 1)?;
    transparent(raw, true)?;
    bind(raw, SocketAddr::new(Ipv6Addr::UNSPECIFIED.into(), port))?;
    Ok(std::net::UdpSocket::from(fd))
}

/// A native IPv6-only (`IPV6_V6ONLY = 1`) TCP listener on `[::1]:port` so
/// `EbpfRedirect` can redirect `IPV6_V6ONLY` and source-bound IPv6 sockets
/// without rewriting them to IPv4-mapped addresses.
pub(crate) fn v6_only_tcp_listener(port: u16) -> io::Result<std::net::TcpListener> {
    // SAFETY: plain socket creation; ownership moves immediately into `OwnedFd`.
    let fd = unsafe {
        OwnedFd::from_raw_fd(check(libc::socket(
            libc::AF_INET6,
            libc::SOCK_STREAM | libc::SOCK_CLOEXEC,
            0,
        ))?)
    };
    let raw = fd.as_raw_fd();
    set_int(raw, libc::SOL_SOCKET, libc::SO_REUSEADDR, 1)?;
    set_int(raw, libc::SOL_IPV6, libc::IPV6_V6ONLY, 1)?;
    bind(
        raw,
        SocketAddr::V6(SocketAddrV6::new(Ipv6Addr::LOCALHOST, port, 0, 0)),
    )?;
    // SAFETY: listen on a socket we own.
    check(unsafe { libc::listen(raw, 1024) })?;
    Ok(std::net::TcpListener::from(fd))
}

/// A native IPv6-only (`IPV6_V6ONLY = 1`) non-blocking UDP socket on `[::1]:port`.
pub(crate) fn v6_only_udp_listener(port: u16) -> io::Result<std::net::UdpSocket> {
    let fd = new_udp(libc::AF_INET6)?;
    let raw = fd.as_raw_fd();
    set_int(raw, libc::SOL_SOCKET, libc::SO_REUSEADDR, 1)?;
    set_int(raw, libc::SOL_IPV6, libc::IPV6_V6ONLY, 1)?;
    bind(
        raw,
        SocketAddr::V6(SocketAddrV6::new(Ipv6Addr::LOCALHOST, port, 0, 0)),
    )?;
    Ok(std::net::UdpSocket::from(fd))
}

const NETLINK_SOCK_DIAG: libc::c_int = 4;
const SOCK_DIAG_BY_FAMILY: u16 = 20;
const NLM_F_REQUEST: u16 = 0x0001;
const NLM_F_DUMP: u16 = 0x0300;
const NLMSG_ERROR: u16 = 2;
const NLMSG_DONE: u16 = 3;
const TCP_LISTEN: u8 = 10;

#[repr(C)]
#[derive(Clone, Copy)]
struct NlMsgHdr {
    nlmsg_len: u32,
    nlmsg_type: u16,
    nlmsg_flags: u16,
    nlmsg_seq: u32,
    nlmsg_pid: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct InetDiagSockId {
    idiag_sport: u16,
    idiag_dport: u16,
    idiag_src: [u8; 16],
    idiag_dst: [u8; 16],
    idiag_if: u32,
    idiag_cookie: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct InetDiagReqV2 {
    sdiag_family: u8,
    sdiag_protocol: u8,
    idiag_ext: u8,
    pad: u8,
    idiag_states: u32,
    id: InetDiagSockId,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ReqPacket {
    hdr: NlMsgHdr,
    req: InetDiagReqV2,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct InetDiagMsg {
    idiag_family: u8,
    idiag_state: u8,
    idiag_timer: u8,
    idiag_retrans: u8,
    id: InetDiagSockId,
    idiag_expires: u32,
    idiag_rqueue: u32,
    idiag_wqueue: u32,
    idiag_uid: u32,
    idiag_inode: u32,
}

struct SockDiagState {
    fd: Option<OwnedFd>,
    seq: u32,
}

impl SockDiagState {
    fn new() -> Self {
        Self { fd: None, seq: 0 }
    }
}

static SOCK_DIAG: std::sync::Mutex<Option<SockDiagState>> = std::sync::Mutex::new(None);

fn open_sock_diag_fd() -> Option<OwnedFd> {
    // SAFETY: plain AF_NETLINK socket creation; owned by `OwnedFd`.
    let nl = unsafe {
        let rc = libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_DGRAM | libc::SOCK_CLOEXEC,
            NETLINK_SOCK_DIAG,
        );
        if rc < 0 {
            return None;
        }
        OwnedFd::from_raw_fd(rc)
    };
    let tv = libc::timeval {
        tv_sec: 0,
        tv_usec: 200_000,
    };
    // SAFETY: `tv` outlives `setsockopt` and matches `sizeof(struct timeval)`.
    let rc = unsafe {
        libc::setsockopt(
            nl.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_RCVTIMEO,
            (&tv as *const libc::timeval).cast(),
            size_of::<libc::timeval>() as libc::socklen_t,
        )
    };
    if rc < 0 {
        return None;
    }
    Some(nl)
}

fn send_diag_query(
    fd: RawFd,
    protocol: libc::c_int,
    flags: u16,
    id: InetDiagSockId,
    seq: u32,
) -> bool {
    let pkt = ReqPacket {
        hdr: NlMsgHdr {
            nlmsg_len: size_of::<ReqPacket>() as u32,
            nlmsg_type: SOCK_DIAG_BY_FAMILY,
            nlmsg_flags: flags,
            nlmsg_seq: seq,
            nlmsg_pid: 0,
        },
        req: InetDiagReqV2 {
            sdiag_family: libc::AF_INET6 as u8,
            sdiag_protocol: protocol as u8,
            idiag_ext: 0,
            pad: 0,
            idiag_states: !0,
            id,
        },
    };
    // SAFETY: `pkt` is a stack value valid for `size_of::<ReqPacket>()` bytes.
    let rc = unsafe {
        libc::send(
            fd,
            (&pkt as *const ReqPacket).cast(),
            size_of::<ReqPacket>(),
            0,
        )
    };
    rc == size_of::<ReqPacket>() as isize
}

fn drain_dump(fd: RawFd, buf: &mut [u8]) -> Option<bool> {
    let mut saw_diag = false;
    loop {
        // SAFETY: `buf` is writable for `buf.len()` bytes.
        let n = unsafe { libc::recv(fd, buf.as_mut_ptr().cast(), buf.len(), 0) };
        if n <= 0 {
            return None;
        }
        let total = n as usize;
        let mut off = 0usize;
        while off + size_of::<NlMsgHdr>() <= total {
            let hdr: NlMsgHdr = unsafe { std::ptr::read_unaligned(buf.as_ptr().add(off).cast()) };
            let msg_len = hdr.nlmsg_len as usize;
            if msg_len < size_of::<NlMsgHdr>() || off + msg_len > total {
                return None;
            }
            if hdr.nlmsg_type == NLMSG_DONE {
                return Some(true);
            }
            if hdr.nlmsg_type == NLMSG_ERROR {
                if msg_len >= size_of::<NlMsgHdr>() + 4 {
                    let err: i32 = unsafe {
                        std::ptr::read_unaligned(
                            buf.as_ptr().add(off + size_of::<NlMsgHdr>()).cast(),
                        )
                    };
                    return Some(err == 0 || saw_diag);
                }
                return Some(false);
            }
            if hdr.nlmsg_type == SOCK_DIAG_BY_FAMILY {
                saw_diag = true;
            }
            off += (msg_len + 3) & !3;
        }
    }
}

static TCP_DIAG: std::sync::Mutex<Option<SockDiagState>> = std::sync::Mutex::new(None);

/// Inode and owner of the TCP socket connected from `local` to `remote`,
/// asked of the kernel for that one socket. Reading `/proc/net/tcp` instead
/// costs milliseconds once many closed connections are still listed. `None`
/// when the kernel cannot answer or finds no such connection.
pub(crate) fn tcp_socket(local: SocketAddr, remote: SocketAddr) -> Option<(u64, u32)> {
    let (family, src, dst) = match (local.ip(), remote.ip()) {
        (std::net::IpAddr::V4(l), std::net::IpAddr::V4(r)) => {
            let mut src = [0u8; 16];
            let mut dst = [0u8; 16];
            src[..4].copy_from_slice(&l.octets());
            dst[..4].copy_from_slice(&r.octets());
            (libc::AF_INET, src, dst)
        }
        (std::net::IpAddr::V6(l), std::net::IpAddr::V6(r)) => {
            (libc::AF_INET6, l.octets(), r.octets())
        }
        _ => return None,
    };
    let mut guard = TCP_DIAG.lock().ok()?;
    let state = guard.get_or_insert_with(SockDiagState::new);
    if state.fd.is_none() {
        state.fd = Some(open_sock_diag_fd()?);
    }
    let fd = state.fd.as_ref()?.as_raw_fd();
    state.seq = state.seq.wrapping_add(1);
    let pkt = ReqPacket {
        hdr: NlMsgHdr {
            nlmsg_len: size_of::<ReqPacket>() as u32,
            nlmsg_type: SOCK_DIAG_BY_FAMILY,
            nlmsg_flags: NLM_F_REQUEST,
            nlmsg_seq: state.seq,
            nlmsg_pid: 0,
        },
        req: InetDiagReqV2 {
            sdiag_family: family as u8,
            sdiag_protocol: libc::IPPROTO_TCP as u8,
            idiag_ext: 0,
            pad: 0,
            idiag_states: !0,
            id: InetDiagSockId {
                idiag_sport: local.port().to_be(),
                idiag_dport: remote.port().to_be(),
                idiag_src: src,
                idiag_dst: dst,
                idiag_if: 0,
                // No cookie: match on the addresses alone.
                idiag_cookie: [!0, !0],
            },
        },
    };
    // SAFETY: `pkt` is a stack value valid for `size_of::<ReqPacket>()` bytes.
    let sent = unsafe {
        libc::send(
            fd,
            (&pkt as *const ReqPacket).cast(),
            size_of::<ReqPacket>(),
            0,
        )
    };
    let mut buf = [0u8; 512];
    // SAFETY: `buf` is writable for its length.
    let read = unsafe { libc::recv(fd, buf.as_mut_ptr().cast(), buf.len(), 0) };
    let size = size_of::<NlMsgHdr>() + size_of::<InetDiagMsg>();
    if sent != size_of::<ReqPacket>() as isize || read < size_of::<NlMsgHdr>() as isize {
        // A lost reply would be read as the next query's: start over.
        state.fd = None;
        return None;
    }
    // SAFETY: at least a header was received.
    let hdr: NlMsgHdr = unsafe { std::ptr::read_unaligned(buf.as_ptr().cast()) };
    if hdr.nlmsg_seq != state.seq {
        state.fd = None;
        return None;
    }
    if hdr.nlmsg_type != SOCK_DIAG_BY_FAMILY || (read as usize) < size {
        return None;
    }
    // SAFETY: the header and a whole message were received.
    let msg: InetDiagMsg =
        unsafe { std::ptr::read_unaligned(buf.as_ptr().add(size_of::<NlMsgHdr>()).cast()) };
    // A listener on the same port answers when the connection is gone.
    if msg.idiag_state == TCP_LISTEN || msg.idiag_inode == 0 {
        return None;
    }
    Some((u64::from(msg.idiag_inode), msg.idiag_uid))
}

/// Probe whether the kernel exposes `NETLINK_SOCK_DIAG` for IPv6 UDP sockets.
pub(crate) fn udp6_diag_available() -> bool {
    let Some(nl) = open_sock_diag_fd() else {
        return false;
    };
    let dump_id = InetDiagSockId {
        idiag_sport: 0,
        idiag_dport: 0,
        idiag_src: [0; 16],
        idiag_dst: [0; 16],
        idiag_if: 0,
        idiag_cookie: [u32::MAX, u32::MAX],
    };
    if !send_diag_query(
        nl.as_raw_fd(),
        libc::IPPROTO_UDP,
        NLM_F_REQUEST | NLM_F_DUMP,
        dump_id,
        1,
    ) {
        return false;
    }
    let mut buf = [0u8; 8192];
    drain_dump(nl.as_raw_fd(), &mut buf).unwrap_or(false)
}

/// Query the Linux kernel's 64-bit socket cookie (`bpf_get_socket_cookie`) for
/// the client IPv6 socket at `peer` talking to our `[::1]` listener `local`.
pub(crate) fn socket_cookie_v6(
    peer: SocketAddrV6,
    local: SocketAddrV6,
    protocol: libc::c_int,
) -> Option<u64> {
    let mut guard = SOCK_DIAG.lock().ok()?;
    let state = guard.get_or_insert_with(SockDiagState::new);
    if state.fd.is_none() {
        state.fd = open_sock_diag_fd();
    }
    if protocol == libc::IPPROTO_TCP {
        let fd = state.fd.as_ref()?.as_raw_fd();
        let sport_be = peer.port().to_be();
        let dport_be = local.port().to_be();
        let peer_octets = peer.ip().octets();
        let local_octets = local.ip().octets();
        let mut buf = [0u8; 8192];
        let mut broken_socket = false;
        state.seq = state.seq.wrapping_add(1);
        let exact = InetDiagSockId {
            idiag_sport: sport_be,
            idiag_dport: dport_be,
            idiag_src: peer_octets,
            idiag_dst: local_octets,
            idiag_if: peer.scope_id(),
            idiag_cookie: [u32::MAX, u32::MAX],
        };
        if send_diag_query(fd, protocol, NLM_F_REQUEST, exact, state.seq) {
            // SAFETY: `buf` is writable for `buf.len()` bytes.
            let n = unsafe { libc::recv(fd, buf.as_mut_ptr().cast(), buf.len(), 0) };
            if n < 0 {
                broken_socket = true;
            } else if n >= size_of::<NlMsgHdr>() as isize {
                // SAFETY: bounds checked above; unaligned reads handle arbitrary packing.
                let hdr: NlMsgHdr = unsafe { std::ptr::read_unaligned(buf.as_ptr().cast()) };
                if hdr.nlmsg_seq != state.seq {
                    broken_socket = true;
                } else if hdr.nlmsg_type == SOCK_DIAG_BY_FAMILY
                    && n >= (size_of::<NlMsgHdr>() + size_of::<InetDiagMsg>()) as isize
                    && (hdr.nlmsg_len as usize) >= size_of::<NlMsgHdr>() + size_of::<InetDiagMsg>()
                {
                    let msg: InetDiagMsg = unsafe {
                        std::ptr::read_unaligned(buf.as_ptr().add(size_of::<NlMsgHdr>()).cast())
                    };
                    let cookie = u64::from(msg.id.idiag_cookie[0])
                        | (u64::from(msg.id.idiag_cookie[1]) << 32);
                    if cookie != 0 && cookie != u64::MAX {
                        return Some(cookie);
                    }
                }
            }
        } else {
            broken_socket = true;
        }
        if broken_socket {
            state.fd = None;
            return None;
        }
    }

    dump_socket_cookies_v6(state, &[peer], local, protocol)
        .into_iter()
        .next()
        .flatten()
}

/// Resolve 64-bit socket cookies for a batch of client IPv6 peers talking to
/// `local` in a single `NETLINK_SOCK_DIAG` dump.
pub(crate) fn socket_cookies_v6_batch(
    peers: &[SocketAddrV6],
    local: SocketAddrV6,
    protocol: libc::c_int,
) -> Vec<Option<u64>> {
    if peers.is_empty() {
        return Vec::new();
    }
    let Ok(mut guard) = SOCK_DIAG.lock() else {
        return vec![None; peers.len()];
    };
    let state = guard.get_or_insert_with(SockDiagState::new);
    if state.fd.is_none() {
        state.fd = open_sock_diag_fd();
    }
    if state.fd.is_none() {
        return vec![None; peers.len()];
    }
    dump_socket_cookies_v6(state, peers, local, protocol)
}

fn dump_socket_cookies_v6(
    state: &mut SockDiagState,
    peers: &[SocketAddrV6],
    local: SocketAddrV6,
    protocol: libc::c_int,
) -> Vec<Option<u64>> {
    let Some(fd) = state.fd.as_ref().map(AsRawFd::as_raw_fd) else {
        return vec![None; peers.len()];
    };
    let dport_be = local.port().to_be();
    let local_octets = local.ip().octets();
    let targets: Vec<(u16, u16, [u8; 16])> = peers
        .iter()
        .map(|p| (p.port(), p.port().to_be(), p.ip().octets()))
        .collect();
    let mut best: Vec<Option<(u8, u64)>> = vec![None; peers.len()];

    state.seq = state.seq.wrapping_add(1);
    let expected_seq = state.seq;
    let dump_id = InetDiagSockId {
        idiag_sport: 0,
        idiag_dport: 0,
        idiag_src: [0; 16],
        idiag_dst: [0; 16],
        idiag_if: 0,
        idiag_cookie: [u32::MAX, u32::MAX],
    };
    if !send_diag_query(
        fd,
        protocol,
        NLM_F_REQUEST | NLM_F_DUMP,
        dump_id,
        expected_seq,
    ) {
        state.fd = None;
        return vec![None; peers.len()];
    }

    let mut buf = [0u8; 8192];
    let mut broken_socket = false;
    loop {
        // SAFETY: `buf` is writable for `buf.len()` bytes.
        let n = unsafe { libc::recv(fd, buf.as_mut_ptr().cast(), buf.len(), 0) };
        if n <= 0 {
            // Reset socket so a timed-out dump cannot desynchronize subsequent queries.
            broken_socket = true;
            break;
        }
        let total = n as usize;
        let mut off = 0usize;
        let mut finished = false;
        while off + size_of::<NlMsgHdr>() <= total {
            // SAFETY: `off + size_of::<NlMsgHdr>() <= total`.
            let hdr: NlMsgHdr = unsafe { std::ptr::read_unaligned(buf.as_ptr().add(off).cast()) };
            let msg_len = hdr.nlmsg_len as usize;
            if msg_len < size_of::<NlMsgHdr>() || off + msg_len > total {
                broken_socket = true;
                finished = true;
                break;
            }
            if hdr.nlmsg_seq != expected_seq {
                broken_socket = true;
                finished = true;
                break;
            }
            if hdr.nlmsg_type == NLMSG_DONE || hdr.nlmsg_type == NLMSG_ERROR {
                finished = true;
                break;
            }
            if hdr.nlmsg_type == SOCK_DIAG_BY_FAMILY
                && msg_len >= size_of::<NlMsgHdr>() + size_of::<InetDiagMsg>()
            {
                // SAFETY: `off + size_of::<NlMsgHdr>() + size_of::<InetDiagMsg>() <= total`.
                let msg: InetDiagMsg = unsafe {
                    std::ptr::read_unaligned(buf.as_ptr().add(off + size_of::<NlMsgHdr>()).cast())
                };
                if !(protocol == libc::IPPROTO_TCP && msg.idiag_state == TCP_LISTEN) {
                    let cookie = u64::from(msg.id.idiag_cookie[0])
                        | (u64::from(msg.id.idiag_cookie[1]) << 32);
                    if cookie != 0 && cookie != u64::MAX {
                        let exact_dst =
                            msg.id.idiag_dport == dport_be && msg.id.idiag_dst == local_octets;
                        let wild_dst = protocol == libc::IPPROTO_UDP
                            && msg.id.idiag_dport == 0
                            && msg.id.idiag_dst == [0u8; 16];
                        if exact_dst || wild_dst {
                            for (idx, &(peer_port, sport_be, peer_octets)) in
                                targets.iter().enumerate()
                            {
                                if msg.id.idiag_sport != sport_be {
                                    continue;
                                }
                                let src_ok = msg.id.idiag_src == [0u8; 16]
                                    || msg.id.idiag_src == peer_octets;
                                if !src_ok {
                                    continue;
                                }
                                let wild_udp = wild_dst
                                    && !(peer_port == local.port()
                                        && msg.id.idiag_src == local_octets);
                                let score = if exact_dst {
                                    2
                                } else if wild_udp {
                                    1
                                } else {
                                    0
                                };
                                if score > 0 && best[idx].is_none_or(|(prev, _)| score > prev) {
                                    best[idx] = Some((score, cookie));
                                }
                            }
                        }
                    }
                }
            }
            off += (msg_len + 3) & !3;
        }
        if finished {
            break;
        }
    }
    if broken_socket {
        state.fd = None;
    }
    best.into_iter()
        .map(|entry| entry.map(|(_, c)| c))
        .collect()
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
    fn the_kernel_names_the_socket_of_one_connection() {
        use std::os::fd::AsRawFd;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (local, remote) = (client.local_addr().unwrap(), client.peer_addr().unwrap());
        // A sandbox may refuse netlink; the caller then reads /proc instead.
        let Some((inode, _)) = tcp_socket(local, remote) else {
            assert!(
                open_sock_diag_fd().is_none(),
                "netlink works but found nothing"
            );
            return;
        };
        let link = std::fs::read_link(format!("/proc/self/fd/{}", client.as_raw_fd())).unwrap();
        assert_eq!(link.to_str(), Some(format!("socket:[{inode}]").as_str()));
        // The listener on the server's port is not that connection.
        let gone = std::net::SocketAddr::new(local.ip(), 1);
        assert_eq!(tcp_socket(remote, gone), None);
    }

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
        let listener = pktinfo_listener(0, "lo").unwrap();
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
    fn socket_cookie_v6_matches_so_cookie_for_v6only_tcp_and_udp() {
        const SO_COOKIE: libc::c_int = 57;
        fn so_cookie(fd: RawFd) -> u64 {
            let mut cookie = 0u64;
            let mut len = size_of::<u64>() as libc::socklen_t;
            let rc = unsafe {
                libc::getsockopt(
                    fd,
                    libc::SOL_SOCKET,
                    SO_COOKIE,
                    (&mut cookie as *mut u64).cast(),
                    &mut len,
                )
            };
            assert_eq!(rc, 0);
            assert_ne!(cookie, 0);
            cookie
        }

        let Ok(tcp_listener) = v6_only_tcp_listener(0) else {
            return; // IPv6 disabled on this host
        };
        let SocketAddr::V6(tcp_local) = tcp_listener.local_addr().unwrap() else {
            panic!("expected v6 addr");
        };
        let tcp_client = std::net::TcpStream::connect(SocketAddr::V6(tcp_local)).unwrap();
        let (_accepted, SocketAddr::V6(tcp_peer)) = tcp_listener.accept().unwrap() else {
            panic!("expected v6 peer");
        };
        assert_eq!(
            socket_cookie_v6(tcp_peer, tcp_local, libc::IPPROTO_TCP),
            Some(so_cookie(tcp_client.as_raw_fd()))
        );

        let udp_listener = v6_only_udp_listener(0).unwrap();
        let SocketAddr::V6(udp_local) = udp_listener.local_addr().unwrap() else {
            panic!("expected v6 addr");
        };
        // Unconnected IPV6_V6ONLY UDP socket bound to `[::1]:0`.
        let unconnected = v6_only_udp_listener(0).unwrap();
        unconnected.set_nonblocking(false).unwrap();
        unconnected
            .send_to(b"u6", SocketAddr::V6(udp_local))
            .unwrap();
        let mut buf = [0u8; 8];
        let SocketAddr::V6(udp_peer) = (loop {
            match udp_listener.recv_from(&mut buf) {
                Ok((_, from)) => break from,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(5))
                }
                Err(e) => panic!("{e}"),
            }
        }) else {
            panic!("expected v6 peer");
        };
        assert_eq!(
            socket_cookie_v6(udp_peer, udp_local, libc::IPPROTO_UDP),
            Some(so_cookie(unconnected.as_raw_fd()))
        );

        // Connected IPV6_V6ONLY UDP socket.
        let connected = v6_only_udp_listener(0).unwrap();
        connected.set_nonblocking(false).unwrap();
        connected.connect(SocketAddr::V6(udp_local)).unwrap();
        connected.send(b"c6").unwrap();
        let SocketAddr::V6(conn_peer) = (loop {
            match udp_listener.recv_from(&mut buf) {
                Ok((_, from)) => break from,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(5))
                }
                Err(e) => panic!("{e}"),
            }
        }) else {
            panic!("expected v6 peer");
        };
        assert_eq!(
            socket_cookie_v6(conn_peer, udp_local, libc::IPPROTO_UDP),
            Some(so_cookie(connected.as_raw_fd()))
        );
        assert_eq!(
            socket_cookies_v6_batch(&[udp_peer, conn_peer], udp_local, libc::IPPROTO_UDP),
            vec![
                Some(so_cookie(unconnected.as_raw_fd())),
                Some(so_cookie(connected.as_raw_fd())),
            ]
        );
    }
}
