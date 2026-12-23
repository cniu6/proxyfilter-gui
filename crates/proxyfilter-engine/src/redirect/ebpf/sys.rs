//! The `bpf(2)` calls the engine needs: one map, program loads, cgroup links
//! and map lookups. Links detach by themselves when their descriptor closes,
//! so a crashed process leaves no hook behind.

use super::asm::Insn;
use anyhow::{bail, Result};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

const MAP_CREATE: libc::c_long = 0;
const MAP_LOOKUP_ELEM: libc::c_long = 1;
const PROG_LOAD: libc::c_long = 5;
const LINK_CREATE: libc::c_long = 28;
const MAP_TYPE_LRU_HASH: u32 = 9;
const PROG_TYPE_CGROUP_SOCK_ADDR: u32 = 18;
const ATTR_SIZE: usize = 144;

/// `union bpf_attr`, filled through byte offsets taken from the uapi header.
struct Attr([u8; ATTR_SIZE]);

impl Attr {
    fn new() -> Self {
        Self([0; ATTR_SIZE])
    }

    fn u32(&mut self, off: usize, v: u32) -> &mut Self {
        self.0[off..off + 4].copy_from_slice(&v.to_ne_bytes());
        self
    }

    fn u64(&mut self, off: usize, v: u64) -> &mut Self {
        self.0[off..off + 8].copy_from_slice(&v.to_ne_bytes());
        self
    }

    fn call(&mut self, cmd: libc::c_long) -> io::Result<libc::c_long> {
        // SAFETY: the attribute buffer is the size we pass and outlives the call;
        // every pointer stored in it refers to memory the caller keeps alive.
        let rc = unsafe { libc::syscall(libc::SYS_bpf, cmd, self.0.as_mut_ptr(), ATTR_SIZE) };
        if rc < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(rc)
        }
    }

    fn fd(&mut self, cmd: libc::c_long) -> io::Result<OwnedFd> {
        let fd = self.call(cmd)? as RawFd;
        // SAFETY: the kernel just returned this descriptor to us.
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }
}

/// An LRU hash map with `u32` keys.
pub(crate) fn create_map(value_size: u32, entries: u32) -> io::Result<OwnedFd> {
    create_map_sized(4, value_size, entries)
}

/// An LRU hash map with `key_size`-byte keys.
pub(crate) fn create_map_sized(
    key_size: u32,
    value_size: u32,
    entries: u32,
) -> io::Result<OwnedFd> {
    Attr::new()
        .u32(0, MAP_TYPE_LRU_HASH)
        .u32(4, key_size)
        .u32(8, value_size)
        .u32(12, entries)
        .fd(MAP_CREATE)
}

/// Load a cgroup socket-address program for one attach point. The verifier
/// log is included in the error so a rejected program is explained.
pub(crate) fn load(insns: &[Insn], attach: u32) -> Result<OwnedFd> {
    let license = c"GPL";
    let mut log = vec![0u8; 64 * 1024];
    let mut attr = Attr::new();
    attr.u32(0, PROG_TYPE_CGROUP_SOCK_ADDR)
        .u32(4, insns.len() as u32)
        .u64(8, insns.as_ptr() as u64)
        .u64(16, license.as_ptr() as u64)
        .u32(68, attach);
    match attr.fd(PROG_LOAD) {
        Ok(fd) => Ok(fd),
        Err(first) => {
            // Load again with logging only to explain the failure.
            attr.u32(24, 1)
                .u32(28, log.len() as u32)
                .u64(32, log.as_mut_ptr() as u64);
            let _ = attr.fd(PROG_LOAD);
            let end = log.iter().position(|&b| b == 0).unwrap_or(log.len());
            let text = String::from_utf8_lossy(&log[..end]);
            let tail: Vec<&str> = text.lines().rev().take(6).collect();
            bail!(
                "内核拒绝加载 eBPF 程序（挂载点 {attach}）：{first}；{}",
                tail.into_iter().rev().collect::<Vec<_>>().join(" | ")
            )
        }
    }
}

/// Attach `prog` to the cgroup `cgroup` through a link owned by the caller.
pub(crate) fn link(prog: &OwnedFd, cgroup: &OwnedFd, attach: u32) -> io::Result<OwnedFd> {
    Attr::new()
        .u32(0, prog.as_raw_fd() as u32)
        .u32(4, cgroup.as_raw_fd() as u32)
        .u32(8, attach)
        .fd(LINK_CREATE)
}

/// Copy the value for `key` out of `map`, or `None` when absent.
pub(crate) fn lookup<const N: usize>(map: &OwnedFd, key: u32) -> Option<[u8; N]> {
    let mut value = [0u8; N];
    let key = key.to_ne_bytes();
    let mut attr = Attr::new();
    attr.u32(0, map.as_raw_fd() as u32)
        .u64(8, key.as_ptr() as u64)
        .u64(16, value.as_mut_ptr() as u64);
    attr.call(MAP_LOOKUP_ELEM).ok().map(|_| value)
}

/// Copy the value for a 64-bit `key` out of `map`, or `None` when absent.
pub(crate) fn lookup_u64<const N: usize>(map: &OwnedFd, key: u64) -> Option<[u8; N]> {
    let mut value = [0u8; N];
    let key = key.to_ne_bytes();
    let mut attr = Attr::new();
    attr.u32(0, map.as_raw_fd() as u32)
        .u64(8, key.as_ptr() as u64)
        .u64(16, value.as_mut_ptr() as u64);
    attr.call(MAP_LOOKUP_ELEM).ok().map(|_| value)
}

/// Convert a Linux user-space `stat.st_dev` (`gnu_dev_makedev` / `new_encode_dev`)
/// into the kernel's internal 32-bit `MKDEV(major, minor)` (`12:20`) expected by
/// `bpf_get_ns_current_pid_tgid` (`ns_match`).
pub(crate) const fn kernel_dev_t(st_dev: u64) -> u64 {
    let major = ((st_dev >> 8) & 0x0fff) | ((st_dev >> 32) & !0x0fff);
    let minor = (st_dev & 0xff) | ((st_dev >> 12) & !0xff);
    ((major & 0x0fff) << 20) | (minor & 0x000f_ffff)
}

/// Inode of the machine's initial PID namespace (`PROC_PID_INIT_INO`).
const INIT_PIDNS_INO: u64 = 0xEFFF_FFFC;

/// Kernel `(dev_t, ino)` of this process's PID namespace when it is not the
/// machine's own (WSL2, Docker, LXC, `unshare --pid`): hooks then have to
/// translate process ids to match our `/proc` and `std::process::id()`. The
/// helper for that exists for these hooks since Linux 6.10 only, so it is not
/// used on an ordinary host, where the plain id is already the right one.
pub(crate) fn nested_pidns() -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata("/proc/self/ns/pid").ok()?;
    (meta.ino() != INIT_PIDNS_INO).then(|| (kernel_dev_t(meta.dev()), meta.ino()))
}

/// `(major, minor)` of the running kernel.
pub(crate) fn kernel_version() -> Option<(u32, u32)> {
    parse_version(&std::fs::read_to_string("/proc/sys/kernel/osrelease").ok()?)
}

fn parse_version(release: &str) -> Option<(u32, u32)> {
    let mut parts = release.split(|c: char| !c.is_ascii_digit());
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

/// Why this kernel cannot run the hooks, as the version it would take.
pub(crate) fn missing_kernel() -> Option<&'static str> {
    needs_kernel(kernel_version()?, nested_pidns().is_some())
}

fn needs_kernel(version: (u32, u32), nested: bool) -> Option<&'static str> {
    if version < (5, 14) {
        Some("Linux 5.14+")
    } else if nested && version < (6, 10) {
        Some("Linux 6.10+")
    } else {
        None
    }
}

/// Cookie of this process's network namespace (Linux 5.14+).
pub(crate) fn netns_cookie() -> io::Result<u64> {
    const SO_NETNS_COOKIE: libc::c_int = 71;
    let sock = std::net::UdpSocket::bind("127.0.0.1:0")?;
    let mut cookie = 0u64;
    let mut len = std::mem::size_of::<u64>() as libc::socklen_t;
    // SAFETY: cookie and len are valid for the duration of the call.
    let rc = unsafe {
        libc::getsockopt(
            sock.as_raw_fd(),
            libc::SOL_SOCKET,
            SO_NETNS_COOKIE,
            (&mut cookie as *mut u64).cast(),
            &mut len,
        )
    };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(cookie)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn userspace_makedev(major: u64, minor: u64) -> u64 {
        (minor & 0xff)
            | ((major & 0x0fff) << 8)
            | ((minor & !0xff) << 12)
            | ((major & !0x0fff) << 32)
    }

    #[test]
    fn kernel_dev_t_translates_userspace_st_dev_to_kernel_mkdev() {
        assert_eq!(kernel_dev_t(userspace_makedev(0, 4)), 4);
        assert_eq!(kernel_dev_t(userspace_makedev(8, 1)), (8 << 20) | 1);
        assert_eq!(
            kernel_dev_t(userspace_makedev(259, 0x1_0203)),
            (259 << 20) | 0x1_0203
        );
    }

    #[test]
    fn an_older_kernel_is_only_a_problem_inside_a_container() {
        assert_eq!(parse_version("6.8.0-163-generic\n"), Some((6, 8)));
        assert_eq!(
            parse_version("5.15.167.4-microsoft-standard-WSL2"),
            Some((5, 15))
        );
        assert_eq!(parse_version("6.18-rc1"), Some((6, 18)));
        assert_eq!(parse_version("odd"), None);
        assert_eq!(needs_kernel((6, 8), false), None);
        assert_eq!(needs_kernel((5, 14), false), None);
        assert_eq!(needs_kernel((6, 8), true), Some("Linux 6.10+"));
        assert_eq!(needs_kernel((6, 10), true), None);
        assert_eq!(needs_kernel((5, 10), false), Some("Linux 5.14+"));
    }
}
