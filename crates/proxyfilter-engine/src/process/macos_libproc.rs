//! Read-only macOS process and socket ownership through `libproc`.
//!
//! `libproc` exposes each process's open sockets with their local and remote
//! endpoints (`PROC_PIDFDSOCKETINFO`), which is what `lsof -i` reads. The
//! socket structures are not in the `libc` crate, so the parts needed here are
//! declared from XNU's `sys/proc_info.h`. Parsing is kept platform-neutral so
//! it is unit tested everywhere; only the system calls are macOS-only.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

/// `SOCKINFO_IN` and `SOCKINFO_TCP` in `socket_info.soi_kind`.
const SOCKINFO_IN: i32 = 1;
const SOCKINFO_TCP: i32 = 2;
/// `insi_vflag` bits.
const INI_IPV4: u8 = 0x1;
const INI_IPV6: u8 = 0x2;
/// `tcpsi_state` value for a listening socket (`TSI_S_LISTEN`).
const TSI_S_LISTEN: i32 = 1;

// FFI layout from XNU; several fields exist only to keep offsets right.
#[allow(dead_code)]
#[repr(C)]
#[derive(Clone, Copy)]
struct ProcFileInfo {
    fi_openflags: u32,
    fi_status: u32,
    fi_offset: i64,
    fi_type: i32,
    fi_guardflags: u32,
}

// FFI layout from XNU; several fields exist only to keep offsets right.
#[allow(dead_code)]
#[repr(C)]
#[derive(Clone, Copy)]
struct VinfoStat {
    vst_dev: u32,
    vst_mode: u16,
    vst_nlink: u16,
    vst_ino: u64,
    vst_uid: u32,
    vst_gid: u32,
    vst_times: [i64; 8],
    vst_size: i64,
    vst_blocks: i64,
    vst_blksize: i32,
    vst_flags: u32,
    vst_gen: u32,
    vst_rdev: u32,
    vst_qspare: [i64; 2],
}

// FFI layout from XNU; several fields exist only to keep offsets right.
#[allow(dead_code)]
#[repr(C)]
#[derive(Clone, Copy)]
struct SockbufInfo {
    sbi_cc: u32,
    sbi_hiwat: u32,
    sbi_mbcnt: u32,
    sbi_mbmax: u32,
    sbi_lowat: u32,
    sbi_flags: i16,
    sbi_timeo: i16,
}

/// `in_sockinfo`: both address unions are 16 bytes; an IPv4 address sits in
/// the last four bytes (`in4in6_addr`).
// FFI layout from XNU; several fields exist only to keep offsets right.
#[allow(dead_code)]
#[repr(C)]
#[derive(Clone, Copy)]
struct InSockinfo {
    insi_fport: i32,
    insi_lport: i32,
    insi_gencnt: u64,
    insi_flags: u32,
    insi_flow: u32,
    insi_vflag: u8,
    insi_ip_ttl: u8,
    rfu_1: u32,
    insi_faddr: [u8; 16],
    insi_laddr: [u8; 16],
    insi_v4_tos: u8,
    insi_v6: [u32; 3],
}

// FFI layout from XNU; several fields exist only to keep offsets right.
#[allow(dead_code)]
#[repr(C)]
#[derive(Clone, Copy)]
struct TcpSockinfo {
    tcpsi_ini: InSockinfo,
    tcpsi_state: i32,
    tcpsi_timer: [i32; 4],
    tcpsi_mss: i32,
    tcpsi_flags: u32,
    rfu_1: u32,
    tcpsi_tp: u64,
}

// FFI layout from XNU; several fields exist only to keep offsets right.
#[allow(dead_code)]
#[repr(C)]
#[derive(Clone, Copy)]
struct SocketInfo {
    soi_stat: VinfoStat,
    soi_so: u64,
    soi_pcb: u64,
    soi_type: i32,
    soi_protocol: i32,
    soi_family: i32,
    soi_options: i16,
    soi_linger: i16,
    soi_state: i16,
    soi_qlen: i16,
    soi_incqlen: i16,
    soi_qlimit: i16,
    soi_timeo: i16,
    soi_error: u16,
    soi_oobmark: u32,
    soi_rcv: SockbufInfo,
    soi_snd: SockbufInfo,
    soi_kind: i32,
    rfu_1: u32,
    /// Union of the per-kind records; the largest (`un_sockinfo`) is 520
    /// bytes. Extra room is harmless because the kernel only checks a minimum.
    soi_proto: [u64; 66],
}

// FFI layout from XNU; several fields exist only to keep offsets right.
#[allow(dead_code)]
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct SocketFdinfo {
    pfi: ProcFileInfo,
    psi: SocketInfo,
}

impl SocketFdinfo {
    #[cfg(any(target_os = "macos", test))]
    fn zeroed() -> Self {
        // SAFETY: every field is an integer or an integer array.
        unsafe { std::mem::zeroed() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SockProto {
    Tcp,
    Udp,
}

/// The parts of one inet socket that matter for ownership lookups.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InetSocket {
    pub proto: SockProto,
    pub local: SocketAddr,
    pub remote: SocketAddr,
    pub listening: bool,
    /// XNU `tcpsi_state` (`TSI_S_*`) for TCP, `None` for UDP.
    pub tcp_state: Option<i32>,
}

fn address(vflag: u8, raw: [u8; 16]) -> Option<IpAddr> {
    // Check INI_IPV6 before INI_IPV4: default dual-stack AF_INET6 sockets on XNU
    // have both flags set (`INI_IPV4 | INI_IPV6`), and `to_canonical()` still
    // collapses IPv4-mapped `::ffff:a.b.c.d` addresses to `IpAddr::V4`.
    if vflag & INI_IPV6 != 0 {
        Some(IpAddr::V6(Ipv6Addr::from(raw)).to_canonical())
    } else if vflag & INI_IPV4 != 0 {
        Some(IpAddr::V4(Ipv4Addr::new(
            raw[12], raw[13], raw[14], raw[15],
        )))
    } else {
        None
    }
}

/// `insi_lport` / `insi_fport` hold the port in network byte order.
fn port(raw: i32) -> u16 {
    u16::from_be(raw as u16)
}

/// Decode an inet socket record, or `None` for anything else.
pub(crate) fn decode(info: &SocketFdinfo) -> Option<InetSocket> {
    let psi = &info.psi;
    let proto = match psi.soi_protocol {
        6 => SockProto::Tcp,
        17 => SockProto::Udp,
        _ => return None,
    };
    let base = psi.soi_proto.as_ptr().cast::<u8>();
    // SAFETY: the union buffer is larger than both records and aligned to 8;
    // the records only contain integers, so any bit pattern is valid.
    let (ini, tcp_state) = match psi.soi_kind {
        SOCKINFO_TCP => {
            let tcp = unsafe { base.cast::<TcpSockinfo>().read_unaligned() };
            (tcp.tcpsi_ini, Some(tcp.tcpsi_state))
        }
        SOCKINFO_IN => (unsafe { base.cast::<InSockinfo>().read_unaligned() }, None),
        _ => return None,
    };
    let listening = tcp_state == Some(TSI_S_LISTEN);
    let local = SocketAddr::new(
        address(ini.insi_vflag, ini.insi_laddr)?,
        port(ini.insi_lport),
    );
    let remote = SocketAddr::new(
        address(ini.insi_vflag, ini.insi_faddr)?,
        port(ini.insi_fport),
    );
    Some(InetSocket {
        proto,
        local,
        remote,
        listening,
        tcp_state: if proto == SockProto::Tcp {
            tcp_state
        } else {
            None
        },
    })
}

fn canonical(addr: SocketAddr) -> SocketAddr {
    SocketAddr::new(addr.ip().to_canonical(), addr.port())
}

/// Rank how well `sock` answers for a flow from `local` to `remote`; lower is
/// better. TCP needs the exact tuple. UDP prefers a connected socket, then an
/// unconnected one on `local`, then a wildcard bind on the same port.
pub(crate) fn rank(
    sock: &InetSocket,
    proto: SockProto,
    local: SocketAddr,
    remote: SocketAddr,
) -> Option<u8> {
    if sock.proto != proto || sock.listening {
        return None;
    }
    let (local, remote) = (canonical(local), canonical(remote));
    let canonical_sock_local = canonical(sock.local);
    let canonical_sock_remote = canonical(sock.remote);
    // Only a concrete pair (both endpoints non-wildcard) can say its family.
    // A wildcard bind stays family-agnostic for dual-stack sockets.
    let crossed = |local: SocketAddr, remote: SocketAddr| {
        !local.ip().is_unspecified()
            && !remote.ip().is_unspecified()
            && local.ip().to_canonical().is_ipv4() != remote.ip().to_canonical().is_ipv4()
    };
    if crossed(canonical_sock_local, canonical_sock_remote) || crossed(local, remote) {
        return None;
    }
    if sock.local.port() != local.port() {
        return None;
    }
    if proto == SockProto::Tcp {
        return (canonical_sock_local == local && canonical_sock_remote == remote).then_some(0);
    }
    let remote_rank =
        if canonical_sock_remote.port() == 0 && canonical_sock_remote.ip().is_unspecified() {
            1
        } else if canonical_sock_remote == remote {
            0
        } else {
            return None;
        };
    if canonical_sock_local.ip() == local.ip() {
        Some(remote_rank)
    } else if canonical_sock_local.ip().is_unspecified() {
        // An AF_INET `0.0.0.0:port` wildcard can never own a native IPv6 flow.
        if canonical_sock_local.is_ipv4() && local.is_ipv6() {
            return None;
        }
        Some(2 + remote_rank)
    } else {
        None
    }
}

/// Every distinct PID at the best rank, in the order it was reported.
pub(crate) fn best_pids(matches: impl IntoIterator<Item = (u8, u32)>) -> Vec<u32> {
    let mut best = u8::MAX;
    let mut pids = Vec::new();
    for (score, pid) in matches {
        if score < best {
            best = score;
            pids.clear();
        }
        if score == best && !pids.contains(&pid) {
            pids.push(pid);
        }
    }
    pids
}

/// Pick one owner among processes holding the same socket.
///
/// A child that is still being started shares every socket and the image of its
/// parent until exec closes them. Processes running the same program match the
/// same rules, so the one that started the others answers. Different programs
/// stay unresolved: guessing would grant one of them another application's rules.
pub(crate) fn shared_owner(
    pids: &[u32],
    path: impl Fn(u32) -> Option<String>,
    parent: impl Fn(u32) -> Option<u32>,
) -> Option<u32> {
    let (first, rest) = pids.split_first()?;
    if rest.is_empty() {
        return Some(*first);
    }
    let program = path(*first)?;
    if rest.iter().any(|pid| path(*pid).as_ref() != Some(&program)) {
        return None;
    }
    pids.iter()
        .copied()
        .find(|pid| parent(*pid).is_none_or(|parent| !pids.contains(&parent)))
}

#[cfg(target_os = "macos")]
mod sys {
    use super::{best_pids, decode, rank, shared_owner, InetSocket, SockProto, SocketFdinfo};
    use crate::process::{process_info, RunningProcessInfo};
    use std::collections::HashMap;
    use std::mem::size_of;
    use std::net::SocketAddr;

    const PROC_PIDFDSOCKETINFO: libc::c_int = 3;

    fn all_pids() -> Vec<i32> {
        // SAFETY: a null buffer asks only for the current count.
        let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
        if count <= 0 {
            return Vec::new();
        }
        let mut pids = vec![0i32; count as usize + 64];
        let bytes = (pids.len() * size_of::<i32>()) as libc::c_int;
        // SAFETY: `pids` holds `bytes` bytes for the whole call.
        let n = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
        if n <= 0 {
            return Vec::new();
        }
        pids.truncate((n as usize).min(pids.len()));
        pids.retain(|pid| *pid > 0);
        pids
    }

    pub(super) fn path(pid: i32) -> Option<String> {
        let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: `buf` is PROC_PIDPATHINFO_MAXSIZE bytes long.
        let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
        if n <= 0 {
            return None;
        }
        buf.truncate(n as usize);
        String::from_utf8(buf).ok()
    }

    fn fds(pid: i32) -> Vec<libc::proc_fdinfo> {
        // SAFETY: a null buffer asks only for the needed size.
        let need =
            unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0) };
        if need <= 0 {
            return Vec::new();
        }
        let room = need as usize / size_of::<libc::proc_fdinfo>() + 32;
        let mut list = vec![
            libc::proc_fdinfo {
                proc_fd: 0,
                proc_fdtype: 0
            };
            room
        ];
        let bytes = (room * size_of::<libc::proc_fdinfo>()) as libc::c_int;
        // SAFETY: `list` holds `bytes` bytes for the whole call.
        let got = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDLISTFDS,
                0,
                list.as_mut_ptr().cast(),
                bytes,
            )
        };
        if got <= 0 {
            return Vec::new();
        }
        list.truncate(got as usize / size_of::<libc::proc_fdinfo>());
        list
    }

    fn socket(pid: i32, fd: i32) -> Option<InetSocket> {
        let mut info = SocketFdinfo::zeroed();
        let size = size_of::<SocketFdinfo>() as libc::c_int;
        // SAFETY: `info` is a plain integer struct of `size` bytes.
        let n = unsafe {
            libc::proc_pidfdinfo(
                pid,
                fd,
                PROC_PIDFDSOCKETINFO,
                (&mut info as *mut SocketFdinfo).cast(),
                size,
            )
        };
        if n <= 0 {
            return None;
        }
        decode(&info)
    }

    /// PIDs among `pids` whose sockets answer best for the flow.
    fn holders(
        pids: impl IntoIterator<Item = i32>,
        proto: SockProto,
        local: SocketAddr,
        remote: SocketAddr,
    ) -> Vec<u32> {
        best_pids(pids.into_iter().flat_map(|pid| {
            fds(pid)
                .into_iter()
                .filter(|fd| fd.proc_fdtype == libc::PROX_FDTYPE_SOCKET as u32)
                .filter_map(move |fd| {
                    socket(pid, fd.proc_fd)
                        .and_then(|sock| rank(&sock, proto, local, remote))
                        .map(|score| (score, pid as u32))
                })
        }))
    }

    pub(super) fn owner(
        proto: SockProto,
        local: SocketAddr,
        remote: SocketAddr,
    ) -> Option<RunningProcessInfo> {
        let choose = |pids: &[u32]| shared_owner(pids, |p| path(p as i32), |p| parent(p as i32));
        let pids = holders(all_pids(), proto, local, remote);
        let owner = choose(&pids).or_else(|| {
            // A child may have finished exec since the scan: it now shows another
            // program but has already dropped the socket, so ask those PIDs again.
            choose(&holders(
                pids.iter().map(|pid| *pid as i32),
                proto,
                local,
                remote,
            ))
        })?;
        process_info(owner, path(owner as i32)?)
    }

    /// `struct proc_bsdshortinfo`, readable for every user's processes.
    #[repr(C)]
    struct ShortBsdInfo {
        pid: u32,
        ppid: u32,
        pgid: u32,
        status: u32,
        comm: [u8; 16],
        flags: u32,
        ids: [u32; 6],
        reserved: u32,
    }
    const PROC_PIDT_SHORTBSDINFO: libc::c_int = 13;

    fn parent(pid: i32) -> Option<u32> {
        // SAFETY: the struct only holds integers.
        let mut info: ShortBsdInfo = unsafe { std::mem::zeroed() };
        let size = size_of::<ShortBsdInfo>() as libc::c_int;
        // SAFETY: `info` is `size` bytes long for the whole call.
        let got = unsafe {
            libc::proc_pidinfo(
                pid,
                PROC_PIDT_SHORTBSDINFO,
                0,
                std::ptr::addr_of_mut!(info).cast(),
                size,
            )
        };
        (got >= size).then_some(info.ppid)
    }

    type Responsible = unsafe extern "C" fn(libc::pid_t) -> libc::pid_t;

    /// launchd starts XPC services, so Safari's network process has launchd as
    /// its parent. This libSystem call, which Activity Monitor's grouping is
    /// built on, names the application it works for. It has no public header:
    /// it is looked up at run time and simply skipped when absent.
    fn responsible_lookup() -> Option<Responsible> {
        // SAFETY: a NUL-terminated name looked up in already loaded images.
        let symbol = unsafe {
            libc::dlsym(
                libc::RTLD_DEFAULT,
                c"responsibility_get_pid_responsible_for_pid".as_ptr(),
            )
        };
        if symbol.is_null() {
            return None;
        }
        // SAFETY: the symbol takes and returns a `pid_t`.
        Some(unsafe { std::mem::transmute::<*mut libc::c_void, Responsible>(symbol) })
    }

    pub(super) fn nodes() -> Vec<crate::process::ProcessNode> {
        let responsible = responsible_lookup();
        all_pids()
            .into_iter()
            .filter_map(|pid| {
                let info = process_info(pid as u32, path(pid)?)?;
                let mut parent = parent(pid).unwrap_or(0);
                if parent == 1 {
                    // SAFETY: the call only reads the given PID.
                    let owner = responsible.map_or(0, |ask| unsafe { ask(pid) });
                    if owner > 1 && owner != pid {
                        parent = owner as u32;
                    }
                }
                Some(crate::process::ProcessNode {
                    pid: pid as u32,
                    parent,
                    name: info.name,
                    path: info.path,
                })
            })
            .collect()
    }

    /// Every inet socket of every inspectable process, with its owner's PID.
    pub(super) fn sockets() -> Vec<(u32, InetSocket)> {
        let mut out = Vec::new();
        for pid in all_pids() {
            for fd in fds(pid) {
                if fd.proc_fdtype == libc::PROX_FDTYPE_SOCKET as u32 {
                    if let Some(sock) = socket(pid, fd.proc_fd) {
                        out.push((pid as u32, sock));
                    }
                }
            }
        }
        out
    }

    pub(super) fn running() -> Vec<RunningProcessInfo> {
        let mut by_path: HashMap<String, RunningProcessInfo> = HashMap::new();
        for pid in all_pids() {
            if let Some(info) = path(pid).and_then(|p| process_info(pid as u32, p)) {
                by_path.entry(info.path.clone()).or_insert(info);
            }
        }
        by_path.into_values().collect()
    }
}

/// Owner of the TCP socket with exactly this local and remote endpoint.
#[cfg(target_os = "macos")]
pub(crate) fn tcp_owner(
    local: SocketAddr,
    remote: SocketAddr,
) -> Option<super::RunningProcessInfo> {
    sys::owner(SockProto::Tcp, local, remote)
}

/// Owner of the UDP socket that sent a datagram from `local` to `remote`.
#[cfg(target_os = "macos")]
pub(crate) fn udp_owner(
    local: SocketAddr,
    remote: SocketAddr,
) -> Option<super::RunningProcessInfo> {
    sys::owner(SockProto::Udp, local, remote)
}

/// Every inet socket with the PID that holds it (duplicates for shared fds).
#[cfg(target_os = "macos")]
pub(crate) fn sockets() -> Vec<(u32, InetSocket)> {
    sys::sockets()
}

/// Executable basename for a PID, if readable.
#[cfg(target_os = "macos")]
pub(crate) fn process_name(pid: u32) -> Option<String> {
    let path = sys::path(pid as i32)?;
    super::process_info(pid, path).map(|p| p.name)
}

/// Executable metadata for a PID, if its path is readable.
#[cfg(target_os = "macos")]
pub(crate) fn process(pid: u32) -> Option<super::RunningProcessInfo> {
    super::process_info(pid, sys::path(pid as i32)?)
}

/// Every process whose executable path is readable, one entry per path.
#[cfg(target_os = "macos")]
pub(crate) fn running_processes() -> Vec<super::RunningProcessInfo> {
    sys::running()
}

/// Every process with a readable executable path and its parent.
#[cfg(target_os = "macos")]
pub(crate) fn nodes() -> Vec<super::ProcessNode> {
    sys::nodes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn layout_matches_xnu_proc_info_h() {
        assert_eq!(size_of::<ProcFileInfo>(), 24);
        assert_eq!(size_of::<VinfoStat>(), 136);
        assert_eq!(size_of::<SockbufInfo>(), 24);
        assert_eq!(size_of::<InSockinfo>(), 80);
        assert_eq!(offset_of!(InSockinfo, insi_faddr), 32);
        assert_eq!(offset_of!(InSockinfo, insi_laddr), 48);
        assert_eq!(offset_of!(TcpSockinfo, tcpsi_state), 80);
        assert_eq!(offset_of!(SocketInfo, soi_kind), 232);
        assert_eq!(offset_of!(SocketInfo, soi_proto), 240);
        assert_eq!(offset_of!(SocketFdinfo, psi), 24);
    }

    fn record(kind: i32, protocol: i32, v6: bool, l: SocketAddr, r: SocketAddr) -> SocketFdinfo {
        let mut info = SocketFdinfo::zeroed();
        info.psi.soi_kind = kind;
        info.psi.soi_protocol = protocol;
        let mut ini: InSockinfo = unsafe { std::mem::zeroed() };
        ini.insi_vflag = if v6 { INI_IPV6 } else { INI_IPV4 };
        ini.insi_lport = i32::from(l.port().to_be());
        ini.insi_fport = i32::from(r.port().to_be());
        for (slot, ip) in [(&mut ini.insi_laddr, l.ip()), (&mut ini.insi_faddr, r.ip())] {
            match ip {
                IpAddr::V4(v4) => slot[12..].copy_from_slice(&v4.octets()),
                IpAddr::V6(v6) => *slot = v6.octets(),
            }
        }
        let base = info.psi.soi_proto.as_mut_ptr().cast::<u8>();
        if kind == SOCKINFO_TCP {
            let tcp = TcpSockinfo {
                tcpsi_ini: ini,
                tcpsi_state: 2,
                tcpsi_timer: [0; 4],
                tcpsi_mss: 0,
                tcpsi_flags: 0,
                rfu_1: 0,
                tcpsi_tp: 0,
            };
            unsafe { base.cast::<TcpSockinfo>().write_unaligned(tcp) };
        } else {
            unsafe { base.cast::<InSockinfo>().write_unaligned(ini) };
        }
        info
    }

    #[test]
    fn best_rank_keeps_every_process_that_ties() {
        assert_eq!(best_pids([(0, 10), (0, 11)]), [10, 11]);
        assert_eq!(best_pids([(0, 10), (0, 10)]), [10]);
        // A lower score from one process outranks another's weaker match.
        assert_eq!(best_pids([(3, 10), (0, 11), (3, 12)]), [11]);
        assert_eq!(best_pids([(1, 10), (1, 10), (0, 11), (0, 12)]), [11, 12]);
        assert!(best_pids([]).is_empty());
    }

    #[test]
    fn a_shared_socket_names_an_owner_only_within_one_program() {
        let path = |pid: u32| match pid {
            10..=12 => Some("/Applications/App.app/Contents/MacOS/App".to_owned()),
            20 => Some("/bin/sleep".to_owned()),
            _ => None,
        };
        // 11 was started by 10; 12 by a process that does not hold the socket.
        let parent = |pid: u32| match pid {
            11 => Some(10),
            _ => Some(1),
        };
        let owner = |pids: &[u32]| shared_owner(pids, path, parent);
        assert_eq!(owner(&[]), None);
        assert_eq!(owner(&[20]), Some(20));
        // A child caught before exec still runs its parent's image.
        assert_eq!(owner(&[10, 11]), Some(10));
        assert_eq!(owner(&[11, 10]), Some(10));
        // Different or unreadable programs are never guessed: attributing the flow
        // to either would apply one app's rules to another.
        assert_eq!(owner(&[10, 20]), None);
        assert_eq!(owner(&[10, 99]), None);
    }

    /// Starting children must not hide the program that owns a connection.
    #[cfg(target_os = "macos")]
    #[test]
    fn starting_children_does_not_hide_the_owner() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let client = std::net::TcpStream::connect(server.local_addr().unwrap()).unwrap();
        let (local, remote) = (client.local_addr().unwrap(), client.peer_addr().unwrap());
        let stop = AtomicBool::new(false);
        let missed = std::thread::scope(|scope| {
            scope.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    let _ = std::process::Command::new("/usr/bin/true").status();
                }
            });
            let missed = (0..150)
                .filter(|_| tcp_owner(local, remote).map(|p| p.pid) != Some(std::process::id()))
                .count();
            stop.store(true, Ordering::Relaxed);
            missed
        });
        assert_eq!(missed, 0);
    }

    #[test]
    fn crossed_address_families_never_match_a_udp_socket() {
        // A TUN flow's two endpoints must be the same family. Without this
        // check a v6 local + v4 remote pair would bind to a wildcard v6 port
        // and falsely identify the owner.
        let v6: SocketAddr = "[2001:db8::2]:5000".parse().unwrap();
        let v4: SocketAddr = "198.18.0.1:53".parse().unwrap();
        let any_v6: SocketAddr = "[::]:0".parse().unwrap();
        let wild = decode(&record(
            SOCKINFO_IN,
            17,
            true,
            "[::]:5000".parse().unwrap(),
            any_v6,
        ))
        .unwrap();
        // A native v6 socket must not answer a v4 flow. (A v4-mapped v6
        // socket is canonicalized to v4 and is covered by the mapped test.)
        assert_eq!(rank(&wild, SockProto::Udp, v6, v4), None);
        assert_eq!(rank(&wild, SockProto::Udp, v4, v6), None);
        // Same-family wildcard still ranks as a fallback.
        assert_eq!(
            rank(
                &wild,
                SockProto::Udp,
                v6,
                "[2001:db8::1]:53".parse().unwrap()
            ),
            Some(3)
        );
    }

    #[test]
    fn decodes_tcp_and_udp_records() {
        let l: SocketAddr = "198.18.0.1:50000".parse().unwrap();
        let r: SocketAddr = "93.184.216.34:443".parse().unwrap();
        let tcp = decode(&record(SOCKINFO_TCP, 6, false, l, r)).unwrap();
        assert_eq!((tcp.proto, tcp.local, tcp.remote), (SockProto::Tcp, l, r));
        assert!(!tcp.listening);
        assert_eq!(tcp.tcp_state, Some(2));
        assert_eq!(rank(&tcp, SockProto::Tcp, l, r), Some(0));
        assert_eq!(rank(&tcp, SockProto::Udp, l, r), None);
        assert_eq!(rank(&tcp, SockProto::Tcp, r, l), None);

        let any: SocketAddr = "[::]:0".parse().unwrap();
        let wild: SocketAddr = "[::]:50000".parse().unwrap();
        let udp = decode(&record(SOCKINFO_IN, 17, true, wild, any)).unwrap();
        assert_eq!(udp.proto, SockProto::Udp);
        assert_eq!(udp.tcp_state, None);
        assert_eq!(rank(&udp, SockProto::Udp, l, r), Some(3));
        assert!(decode(&record(SOCKINFO_IN, 1, false, l, r)).is_none());
    }

    #[test]
    fn native_ipv6_tcp_tuple_ranks_exactly() {
        let l: SocketAddr = "[2001:db8::2]:54000".parse().unwrap();
        let r: SocketAddr = "[2001:db8::1]:443".parse().unwrap();
        let tcp = decode(&record(SOCKINFO_TCP, 6, true, l, r)).unwrap();
        assert_eq!(tcp.proto, SockProto::Tcp);
        assert_eq!(rank(&tcp, SockProto::Tcp, l, r), Some(0));
        let wrong: SocketAddr = "[2001:db8::9]:443".parse().unwrap();
        assert_eq!(rank(&tcp, SockProto::Tcp, l, wrong), None);
        let v4: SocketAddr = "1.1.1.1:443".parse().unwrap();
        assert_eq!(rank(&tcp, SockProto::Tcp, l, v4), None);
    }

    #[test]
    fn mapped_ipv6_compares_as_ipv4() {
        let l: SocketAddr = "[::ffff:198.18.0.1]:5000".parse().unwrap();
        let r: SocketAddr = "[::ffff:1.1.1.1]:53".parse().unwrap();
        let udp = decode(&record(SOCKINFO_IN, 17, true, l, r)).unwrap();
        assert_eq!(
            rank(
                &udp,
                SockProto::Udp,
                "198.18.0.1:5000".parse().unwrap(),
                "1.1.1.1:53".parse().unwrap()
            ),
            Some(0)
        );
    }

    #[test]
    fn dual_stack_v6_flag_keeps_ipv6_and_v4_wildcard_rejects_native_ipv6() {
        // Dual-stack AF_INET6 (`INI_IPV4 | INI_IPV6`) bound to `[::]` must decode as IPv6.
        let dual_v6 = address(INI_IPV4 | INI_IPV6, [0u8; 16]).unwrap();
        assert_eq!(dual_v6, IpAddr::V6(Ipv6Addr::UNSPECIFIED));

        // AF_INET `0.0.0.0:5000` wildcard must never match a native IPv6 UDP flow.
        let v4_wild = decode(&record(
            SOCKINFO_IN,
            17,
            false,
            "0.0.0.0:5000".parse().unwrap(),
            "0.0.0.0:0".parse().unwrap(),
        ))
        .unwrap();
        assert_eq!(
            rank(
                &v4_wild,
                SockProto::Udp,
                "[2001:db8::2]:5000".parse().unwrap(),
                "[2001:db8::1]:53".parse().unwrap(),
            ),
            None
        );
    }
}
