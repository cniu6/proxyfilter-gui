//! `connect` interposed through `LD_PRELOAD`, as proxychains does. A
//! connection that cannot be handed to a running engine is refused rather than
//! sent out directly; only when no engine is running does the program connect
//! as usual.
//!
//! Programs that are statically linked, or that make the system call
//! themselves (Go does), never come through here.
//!
//! `connect` must stay safe in a freshly forked child, so this allocates
//! nothing and takes no lock.

use crate::protocol::{stays_local, Reply, Request, REPLY_LEN, SOCKET_NAME};
use core::ffi::{c_int, c_void};
use std::mem::{size_of, zeroed};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicPtr, Ordering};

type ConnectFn = unsafe extern "C" fn(c_int, *const libc::sockaddr, libc::socklen_t) -> c_int;

static REAL: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

/// The next `connect` after ours, normally the C library's.
unsafe fn real() -> Option<ConnectFn> {
    let mut found = REAL.load(Ordering::Acquire);
    if found.is_null() {
        found = libc::dlsym(libc::RTLD_NEXT, c"connect".as_ptr());
        REAL.store(found, Ordering::Release);
    }
    (!found.is_null()).then(|| std::mem::transmute::<*mut c_void, ConnectFn>(found))
}

unsafe fn errno() -> c_int {
    *libc::__errno_location()
}

unsafe fn set_errno(code: c_int) {
    *libc::__errno_location() = code;
}

/// A destination address in the C layout.
struct Sockaddr {
    storage: libc::sockaddr_storage,
    len: libc::socklen_t,
}

impl Sockaddr {
    unsafe fn new(addr: SocketAddr) -> Self {
        let mut storage: libc::sockaddr_storage = zeroed();
        let out = std::ptr::addr_of_mut!(storage);
        let len = match addr {
            SocketAddr::V4(a) => {
                let mut sin: libc::sockaddr_in = zeroed();
                sin.sin_family = libc::AF_INET as libc::sa_family_t;
                sin.sin_port = a.port().to_be();
                sin.sin_addr.s_addr = u32::from_ne_bytes(a.ip().octets());
                std::ptr::write(out.cast(), sin);
                size_of::<libc::sockaddr_in>()
            }
            SocketAddr::V6(a) => {
                let mut sin: libc::sockaddr_in6 = zeroed();
                sin.sin6_family = libc::AF_INET6 as libc::sa_family_t;
                sin.sin6_port = a.port().to_be();
                sin.sin6_addr.s6_addr = a.ip().octets();
                std::ptr::write(out.cast(), sin);
                size_of::<libc::sockaddr_in6>()
            }
        };
        Self {
            storage,
            len: len as libc::socklen_t,
        }
    }

    fn as_ptr(&self) -> *const libc::sockaddr {
        std::ptr::addr_of!(self.storage).cast()
    }
}

unsafe fn read_sockaddr(name: *const libc::sockaddr, len: libc::socklen_t) -> Option<SocketAddr> {
    let len = len as usize;
    if name.is_null() || len < size_of::<libc::sockaddr_in>() {
        return None;
    }
    let family = c_int::from(std::ptr::read_unaligned(name.cast::<libc::sa_family_t>()));
    if family == libc::AF_INET {
        let a = std::ptr::read_unaligned(name.cast::<libc::sockaddr_in>());
        let ip = Ipv4Addr::from(a.sin_addr.s_addr.to_ne_bytes());
        Some(SocketAddr::new(IpAddr::V4(ip), u16::from_be(a.sin_port)))
    } else if family == libc::AF_INET6 && len >= size_of::<libc::sockaddr_in6>() {
        let a = std::ptr::read_unaligned(name.cast::<libc::sockaddr_in6>());
        let ip = Ipv6Addr::from(a.sin6_addr.s6_addr);
        Some(SocketAddr::new(IpAddr::V6(ip), u16::from_be(a.sin6_port)))
    } else {
        None
    }
}

unsafe fn is_tcp(fd: c_int) -> bool {
    let mut kind: c_int = 0;
    let mut len = size_of::<c_int>() as libc::socklen_t;
    let mut protocol: c_int = 0;
    let got = |option, value: &mut c_int, len: &mut libc::socklen_t| {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            option,
            (value as *mut c_int).cast(),
            len,
        ) == 0
    };
    got(libc::SO_TYPE, &mut kind, &mut len)
        && kind == libc::SOCK_STREAM
        && got(libc::SO_PROTOCOL, &mut protocol, &mut len)
        // SCTP and MPTCP are streams too; MPTCP carries TCP.
        && (protocol == libc::IPPROTO_TCP || protocol == libc::IPPROTO_MPTCP)
}

unsafe fn local_addr(fd: c_int) -> Option<SocketAddr> {
    let mut storage: libc::sockaddr_storage = zeroed();
    let mut len = size_of::<libc::sockaddr_storage>() as libc::socklen_t;
    let name = std::ptr::addr_of_mut!(storage).cast::<libc::sockaddr>();
    (libc::getsockname(fd, name, &mut len) == 0)
        .then(|| read_sockaddr(name, len))
        .flatten()
}

/// The port the socket connects from, binding it first when the program has not.
unsafe fn source_port(fd: c_int, wanted: SocketAddr) -> Result<u16, c_int> {
    if let Some(local) = local_addr(fd).filter(|a| a.port() != 0) {
        // Bound to one adapter's address, the socket cannot reach loopback.
        let ip = local.ip().to_canonical();
        return if ip.is_unspecified() || ip.is_loopback() {
            Ok(local.port())
        } else {
            Err(libc::ENETUNREACH)
        };
    }
    let any = Sockaddr::new(if wanted.is_ipv4() {
        SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0))
    } else {
        SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0))
    });
    if libc::bind(fd, any.as_ptr(), any.len) != 0 {
        return Err(errno());
    }
    local_addr(fd)
        .map(|a| a.port())
        .filter(|port| *port != 0)
        .ok_or(libc::ECONNREFUSED)
}

/// Connect `fd` to the engine's socket in the abstract namespace.
unsafe fn reach_engine(connect: ConnectFn, fd: c_int) -> bool {
    let mut address: libc::sockaddr_un = zeroed();
    address.sun_family = libc::AF_UNIX as libc::sa_family_t;
    // A leading NUL selects the abstract namespace.
    for (slot, byte) in address.sun_path.iter_mut().skip(1).zip(SOCKET_NAME.bytes()) {
        *slot = byte as libc::c_char;
    }
    let len = std::mem::offset_of!(libc::sockaddr_un, sun_path) + 1 + SOCKET_NAME.len();
    connect(
        fd,
        std::ptr::addr_of!(address).cast(),
        len as libc::socklen_t,
    ) == 0
}

/// Anyone may take an abstract name: only this user's or root's engine counts.
unsafe fn trusted(fd: c_int) -> bool {
    let mut cred: libc::ucred = zeroed();
    let mut len = size_of::<libc::ucred>() as libc::socklen_t;
    libc::getsockopt(
        fd,
        libc::SOL_SOCKET,
        libc::SO_PEERCRED,
        std::ptr::addr_of_mut!(cred).cast(),
        &mut len,
    ) == 0
        && (cred.uid == 0 || cred.uid == libc::geteuid())
}

unsafe fn exchange(fd: c_int, request: Request) -> Option<Reply> {
    let patience = libc::timeval {
        tv_sec: 2,
        tv_usec: 0,
    };
    for option in [libc::SO_RCVTIMEO, libc::SO_SNDTIMEO] {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            option,
            std::ptr::addr_of!(patience).cast(),
            size_of::<libc::timeval>() as libc::socklen_t,
        );
    }
    let bytes = request.encode();
    if libc::send(fd, bytes.as_ptr().cast(), bytes.len(), libc::MSG_NOSIGNAL)
        != bytes.len() as isize
    {
        return None;
    }
    let mut reply = [0u8; REPLY_LEN];
    let mut filled = 0;
    while filled < REPLY_LEN {
        let rest = reply.get_mut(filled..)?;
        let got = libc::recv(fd, rest.as_mut_ptr().cast(), rest.len(), 0);
        if got > 0 {
            filled += got as usize;
        } else if got == 0 || errno() != libc::EINTR {
            return None;
        }
    }
    Reply::decode(&reply)
}

/// Ask the engine. `Ok(None)` means none is running.
unsafe fn ask(connect: ConnectFn, request: Request) -> Result<Option<Reply>, ()> {
    let fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0);
    if fd < 0 {
        return Err(());
    }
    let answer = if !reach_engine(connect, fd) {
        if errno() == libc::ECONNREFUSED {
            Ok(None)
        } else {
            Err(())
        }
    } else if !trusted(fd) {
        Ok(None)
    } else {
        exchange(fd, request).map(Some).ok_or(())
    };
    libc::close(fd);
    answer
}

enum Plan {
    Pass,
    Refuse(c_int),
    Redirect(Sockaddr),
}

unsafe fn plan(
    connect: ConnectFn,
    fd: c_int,
    name: *const libc::sockaddr,
    len: libc::socklen_t,
) -> Plan {
    let Some(wanted) = read_sockaddr(name, len) else {
        return Plan::Pass;
    };
    if wanted.port() == 0 || stays_local(wanted.ip()) || !is_tcp(fd) {
        return Plan::Pass;
    }
    let src_port = match source_port(fd, wanted) {
        Ok(port) => port,
        Err(code) => return Plan::Refuse(code),
    };
    let dst = SocketAddr::new(wanted.ip().to_canonical(), wanted.port());
    let request = Request {
        pid: libc::getpid() as u32,
        src_port,
        dst,
    };
    match ask(connect, request) {
        Ok(None) | Ok(Some(Reply::Pass)) => Plan::Pass,
        Ok(Some(Reply::Redirect(port))) => {
            // Keep the socket's own address family.
            let loopback = match (wanted.ip(), dst.ip()) {
                (IpAddr::V4(_), _) => IpAddr::V4(Ipv4Addr::LOCALHOST),
                (IpAddr::V6(_), IpAddr::V4(_)) => IpAddr::V6(Ipv4Addr::LOCALHOST.to_ipv6_mapped()),
                (IpAddr::V6(_), IpAddr::V6(_)) => IpAddr::V6(Ipv6Addr::LOCALHOST),
            };
            Plan::Redirect(Sockaddr::new(SocketAddr::new(loopback, port)))
        }
        Err(()) => Plan::Refuse(libc::ECONNREFUSED),
    }
}

/// Takes the place of the C library's `connect` in a preloaded program.
///
/// # Safety
/// The arguments are those of `connect(2)`.
#[no_mangle]
pub unsafe extern "C" fn connect(
    fd: c_int,
    name: *const libc::sockaddr,
    len: libc::socklen_t,
) -> c_int {
    let Some(connect) = real() else {
        set_errno(libc::ENOSYS);
        return -1;
    };
    let before = errno();
    let plan = plan(connect, fd, name, len);
    set_errno(before);
    match plan {
        Plan::Pass => connect(fd, name, len),
        Plan::Redirect(to) => connect(fd, to.as_ptr(), to.len),
        Plan::Refuse(code) => {
            set_errno(code);
            -1
        }
    }
}
