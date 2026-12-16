//! Unix TUN devices:
//! - Linux: `/dev/net/tun` with `IFF_TUN | IFF_NO_PI` + policy routing: a
//!   dedicated table sends unmarked traffic into the TUN, and the stack marks
//!   its own upstream sockets with `SO_MARK` so they skip that table.
//! - macOS: `PF_SYSTEM` / `SYSPROTO_CONTROL` (`com.apple.net.utun_control`) with
//!   4-byte AF header framing + `ifconfig`/`route` setup and clean teardown;
//!   upstream sockets are pinned to the physical interface with `IP_BOUND_IF`.

use super::device::{OutboundGuard, TunConfig, TunDevice};
use anyhow::{bail, ensure, Context, Result};
use std::os::unix::io::RawFd;
use std::process::Command;
use std::time::Duration;

/// Cross-Unix TUN device (Linux `/dev/net/tun` or macOS `utun`).
pub struct UnixTunDevice {
    name: String,
    mtu: usize,
    fd: RawFd,
    #[cfg(target_os = "macos")]
    has_af_header: bool,
    #[cfg(target_os = "macos")]
    routes_installed: Vec<String>,
    guard: OutboundGuard,
    #[cfg(target_os = "linux")]
    policy_installed: bool,
}

/// Routing table that holds the TUN default route on Linux.
#[cfg(target_os = "linux")]
pub(crate) const LINUX_TUN_TABLE: u32 = 1898;
/// `ip rule` priority of the "use main table, but not its default" rule; the
/// TUN rule sits right after it.
#[cfg(target_os = "linux")]
pub(crate) const LINUX_RULE_PREF: u32 = 1898;
/// Firewall mark on the engine's own upstream sockets.
#[cfg(target_os = "linux")]
pub(crate) const LINUX_OUTBOUND_MARK: u32 = 0x1898;

#[cfg(target_os = "linux")]
fn linux_policy_rules() -> [Vec<String>; 2] {
    let table = LINUX_TUN_TABLE.to_string();
    let mark = format!("{LINUX_OUTBOUND_MARK:#x}");
    [
        vec![
            "pref".into(),
            LINUX_RULE_PREF.to_string(),
            "lookup".into(),
            "main".into(),
            "suppress_prefixlength".into(),
            "0".into(),
        ],
        vec![
            "pref".into(),
            (LINUX_RULE_PREF + 1).to_string(),
            "not".into(),
            "fwmark".into(),
            mark,
            "lookup".into(),
            table,
        ],
    ]
}

/// Remove our rules and table, including leftovers from a crashed run.
#[cfg(target_os = "linux")]
fn linux_remove_policy() {
    for pref in [LINUX_RULE_PREF, LINUX_RULE_PREF + 1] {
        // A crashed run can leave several copies; stop at the first failure.
        for _ in 0..8 {
            let ok = Command::new("ip")
                .args(["-4", "rule", "del", "pref", &pref.to_string()])
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false);
            if !ok {
                break;
            }
        }
    }
    let _ = Command::new("ip")
        .args([
            "-4",
            "route",
            "flush",
            "table",
            &LINUX_TUN_TABLE.to_string(),
        ])
        .output();
}

unsafe impl Send for UnixTunDevice {}
unsafe impl Sync for UnixTunDevice {}

impl UnixTunDevice {
    #[cfg(target_os = "linux")]
    pub fn open(cfg: &TunConfig) -> Result<Self> {
        use std::ffi::CString;

        const IFF_TUN: libc::c_short = 0x0001;
        const IFF_NO_PI: libc::c_short = 0x1000;
        const TUNSETIFF: libc::c_ulong = 0x4004_54ca;

        #[repr(C)]
        struct IfReq {
            name: [u8; 16],
            flags: libc::c_short,
            _pad: [u8; 22],
        }

        let path = CString::new("/dev/net/tun")?;
        let fd = unsafe { libc::open(path.as_ptr(), libc::O_RDWR | libc::O_NONBLOCK) };
        ensure!(
            fd >= 0,
            "打开 /dev/net/tun 失败: {}（请确认内核已加载 tun 模块且具备 CAP_NET_ADMIN / root 权限）",
            std::io::Error::last_os_error()
        );

        let mut req = IfReq {
            name: [0; 16],
            flags: IFF_TUN | IFF_NO_PI,
            _pad: [0; 22],
        };
        let bytes = cfg.name.as_bytes();
        let copy_len = bytes.len().min(15);
        req.name[..copy_len].copy_from_slice(&bytes[..copy_len]);

        let rc = unsafe { libc::ioctl(fd, TUNSETIFF as _, &mut req) };
        if rc < 0 {
            let err = std::io::Error::last_os_error();
            unsafe { libc::close(fd) };
            bail!("Linux TUNSETIFF 创建虚拟网卡失败: {err}");
        }

        let end = req.name.iter().position(|&b| b == 0).unwrap_or(16);
        let actual_name = String::from_utf8_lossy(&req.name[..end]).into_owned();

        let cidr = format!("{}/{}", cfg.ipv4_addr, cfg.ipv4_prefix);
        let mtu_str = cfg.mtu.to_string();
        let mut dev = Self {
            name: actual_name.clone(),
            mtu: usize::from(cfg.mtu),
            fd,
            guard: OutboundGuard::FwMark(LINUX_OUTBOUND_MARK),
            policy_installed: false,
        };

        run_cmd("ip", &["addr", "replace", &cidr, "dev", &actual_name])?;
        run_cmd(
            "ip",
            &["link", "set", "dev", &actual_name, "mtu", &mtu_str, "up"],
        )?;

        // Split routes in the main table would also catch the engine's own
        // upstream sockets and loop them back into the TUN. Policy routing lets
        // marked sockets keep using the main table's real default route.
        linux_remove_policy();
        dev.policy_installed = true;
        let table = LINUX_TUN_TABLE.to_string();
        run_cmd(
            "ip",
            &[
                "-4",
                "route",
                "replace",
                "default",
                "dev",
                &actual_name,
                "table",
                &table,
            ],
        )?;
        for rule in linux_policy_rules() {
            let mut args = vec!["-4", "rule", "add"];
            args.extend(rule.iter().map(String::as_str));
            run_cmd("ip", &args)?;
        }
        Ok(dev)
    }

    #[cfg(target_os = "macos")]
    pub fn open(cfg: &TunConfig) -> Result<Self> {
        const PF_SYSTEM: libc::c_int = 32;
        const SYSPROTO_CONTROL: libc::c_int = 2;
        const AF_SYS_CONTROL: u16 = 2;
        const UTUN_OPT_IFNAME: libc::c_int = 2;
        const CTLIOCGINFO: libc::c_ulong = 0xc064_4e03;

        #[repr(C)]
        struct CtlInfo {
            ctl_id: u32,
            ctl_name: [u8; 96],
        }

        #[repr(C)]
        struct SockAddrCtl {
            sc_len: u8,
            sc_family: u8,
            ss_sysaddr: u16,
            sc_id: u32,
            sc_unit: u32,
            sc_reserved: [u32; 5],
        }

        let fd = unsafe { libc::socket(PF_SYSTEM, libc::SOCK_DGRAM, SYSPROTO_CONTROL) };
        ensure!(
            fd >= 0,
            "创建 macOS utun 控制套接字失败: {}",
            std::io::Error::last_os_error()
        );

        let mut info = CtlInfo {
            ctl_id: 0,
            ctl_name: [0; 96],
        };
        let ctrl = b"com.apple.net.utun_control";
        info.ctl_name[..ctrl.len()].copy_from_slice(ctrl);

        if unsafe { libc::ioctl(fd, CTLIOCGINFO, &mut info) } < 0 {
            let err = std::io::Error::last_os_error();
            unsafe { libc::close(fd) };
            bail!("查询 macOS utun 控制 ID 失败: {err}");
        }

        let addr = SockAddrCtl {
            sc_len: std::mem::size_of::<SockAddrCtl>() as u8,
            sc_family: PF_SYSTEM as u8,
            ss_sysaddr: AF_SYS_CONTROL,
            sc_id: info.ctl_id,
            sc_unit: 0, // Auto-assign next free utunN
            sc_reserved: [0; 5],
        };
        if unsafe {
            libc::connect(
                fd,
                (&addr as *const SockAddrCtl).cast(),
                std::mem::size_of::<SockAddrCtl>() as libc::socklen_t,
            )
        } < 0
        {
            let err = std::io::Error::last_os_error();
            unsafe { libc::close(fd) };
            bail!("连接 macOS utun 设备失败（请确认 root 权限）: {err}");
        }

        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFL);
            libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
        }

        let mut name_buf = [0u8; 32];
        let mut name_len = name_buf.len() as libc::socklen_t;
        unsafe {
            libc::getsockopt(
                fd,
                SYSPROTO_CONTROL,
                UTUN_OPT_IFNAME,
                name_buf.as_mut_ptr().cast(),
                &mut name_len,
            );
        }
        let end = name_buf
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(name_len as usize);
        let actual_name = String::from_utf8_lossy(&name_buf[..end]).into_owned();

        // Find the physical default interface before our routes hide it; the
        // stack pins its upstream sockets there so they skip the utun routes.
        let physical = match macos_default_interface() {
            Ok(name) => name,
            Err(err) => {
                unsafe { libc::close(fd) };
                return Err(err);
            }
        };
        let physical_c = std::ffi::CString::new(physical.clone())?;
        let physical_index = unsafe { libc::if_nametoindex(physical_c.as_ptr()) };
        if physical_index == 0 {
            unsafe { libc::close(fd) };
            bail!("找不到物理网卡 {physical} 的接口编号，无法避免 TUN 回环");
        }

        let ip_str = cfg.ipv4_addr.to_string();
        let mtu_str = cfg.mtu.to_string();
        run_cmd(
            "ifconfig",
            &[
                &actual_name,
                "inet",
                &ip_str,
                &ip_str,
                "mtu",
                &mtu_str,
                "up",
            ],
        )?;
        let mut dev = Self {
            name: actual_name.clone(),
            mtu: usize::from(cfg.mtu),
            fd,
            has_af_header: true,
            routes_installed: Vec::new(),
            guard: OutboundGuard::BoundInterface(physical_index),
        };
        for net in ["0.0.0.0/1", "128.0.0.0/1"] {
            run_cmd(
                "route",
                &["-n", "add", "-net", net, "-interface", &actual_name],
            )?;
            dev.routes_installed.push(net.to_owned());
        }
        Ok(dev)
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    pub fn open(_cfg: &TunConfig) -> Result<Self> {
        bail!("当前 Unix 平台不支持原生 TUN 设备")
    }
}

/// Interface of the current IPv4 default route, e.g. `en0`.
#[cfg(target_os = "macos")]
fn macos_default_interface() -> Result<String> {
    let out = Command::new("route")
        .args(["-n", "get", "default"])
        .output()
        .context("执行 route -n get default 失败")?;
    ensure!(
        out.status.success(),
        "读取默认路由失败: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    parse_route_get_interface(&String::from_utf8_lossy(&out.stdout))
        .context("默认路由没有出口网卡，无法避免 TUN 回环")
}

/// Pull the `interface:` line out of `route -n get` output.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn parse_route_get_interface(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let value = line.trim().strip_prefix("interface:")?.trim();
        (!value.is_empty() && !value.starts_with("utun")).then(|| value.to_owned())
    })
}

fn run_cmd(bin: &str, args: &[&str]) -> Result<()> {
    let out = Command::new(bin)
        .args(args)
        .output()
        .with_context(|| format!("执行 {bin} {args:?} 失败"))?;
    ensure!(
        out.status.success(),
        "{bin} {args:?} 返回错误: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(())
}

impl Drop for UnixTunDevice {
    fn drop(&mut self) {
        #[cfg(target_os = "linux")]
        if self.policy_installed {
            linux_remove_policy();
            self.policy_installed = false;
        }
        #[cfg(target_os = "macos")]
        for net in self.routes_installed.drain(..) {
            let _ = Command::new("route")
                .args(["-n", "delete", "-net", &net, "-interface", &self.name])
                .output();
        }
        if self.fd >= 0 {
            unsafe { libc::close(self.fd) };
            self.fd = -1;
        }
    }
}

impl TunDevice for UnixTunDevice {
    fn name(&self) -> &str {
        &self.name
    }

    fn mtu(&self) -> usize {
        self.mtu
    }

    fn outbound_guard(&self) -> OutboundGuard {
        self.guard
    }

    fn try_recv(&self) -> Result<Option<Vec<u8>>> {
        let mut buf = vec![0u8; self.mtu + 64];
        let n = unsafe { libc::read(self.fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::WouldBlock {
                return Ok(None);
            }
            return Err(err.into());
        }
        if n == 0 {
            return Ok(None);
        }
        buf.truncate(n as usize);
        #[cfg(target_os = "macos")]
        if self.has_af_header {
            if buf.len() <= 4 {
                return Ok(None);
            }
            buf.drain(..4);
        }
        Ok(Some(buf))
    }

    fn wait_readable(&self, timeout: Duration) {
        let mut pfd = libc::pollfd {
            fd: self.fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let ms = timeout.as_millis().min(i32::MAX as u128) as i32;
        unsafe {
            let _ = libc::poll(&mut pfd, 1, ms);
        }
    }

    fn send(&self, packet: &[u8]) -> Result<()> {
        #[cfg(target_os = "macos")]
        let framed: Vec<u8>;
        let slice: &[u8] = {
            #[cfg(target_os = "macos")]
            if self.has_af_header {
                let af: u32 = match packet.first().map(|b| b >> 4) {
                    Some(6) => (libc::AF_INET6 as u32).to_be(),
                    _ => (libc::AF_INET as u32).to_be(),
                };
                let mut v = Vec::with_capacity(4 + packet.len());
                v.extend_from_slice(&af.to_ne_bytes());
                v.extend_from_slice(packet);
                framed = v;
                &framed
            } else {
                packet
            }
            #[cfg(not(target_os = "macos"))]
            {
                packet
            }
        };
        let written = unsafe { libc::write(self.fd, slice.as_ptr().cast(), slice.len()) };
        if written < 0 {
            return Err(std::io::Error::last_os_error()).context("写入 TUN 设备失败");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::parse_route_get_interface;

    #[test]
    fn route_get_output_yields_physical_interface() {
        let text = "   route to: default\ndestination: default\n       mask: default\n    gateway: 192.168.1.1\n  interface: en0\n      flags: <UP,GATEWAY,DONE,STATIC,PRCLONING>\n";
        assert_eq!(parse_route_get_interface(text).as_deref(), Some("en0"));
        // Our own utun must never be chosen as the bypass interface.
        assert_eq!(parse_route_get_interface("  interface: utun4\n"), None);
        assert_eq!(parse_route_get_interface("gateway: 10.0.0.1\n"), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_policy_rules_skip_marked_sockets() {
        let rules = super::linux_policy_rules();
        assert_eq!(
            rules[0].join(" "),
            "pref 1898 lookup main suppress_prefixlength 0"
        );
        assert_eq!(
            rules[1].join(" "),
            "pref 1899 not fwmark 0x1898 lookup 1898"
        );
    }
}
