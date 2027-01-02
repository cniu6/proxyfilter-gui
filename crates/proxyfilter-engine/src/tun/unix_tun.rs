//! Unix TUN devices:
//! - Linux: `/dev/net/tun` with `IFF_TUN | IFF_NO_PI` + policy routing: a
//!   dedicated table sends unmarked traffic into the TUN, and the stack marks
//!   its own upstream sockets with `SO_MARK` so they skip that table.
//! - macOS: `PF_SYSTEM` / `SYSPROTO_CONTROL` (`com.apple.net.utun_control`) with
//!   4-byte AF header framing + `ifconfig`/`route` setup and clean teardown;
//!   upstream sockets are pinned to the physical interface with `IP_BOUND_IF`.

use super::device::{OutboundGuard, TunConfig, TunDevice, WakeControl, Waker};
use anyhow::{bail, ensure, Context, Result};
use parking_lot::Mutex;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
#[cfg(target_os = "linux")]
mod linux_name;
#[cfg(target_os = "linux")]
pub(crate) mod linux_policy;
use std::time::Duration;
#[cfg(target_os = "macos")]
use std::time::Instant;

fn wake_pair() -> Result<(UnixStream, Arc<WakePipe>)> {
    let (rx, tx) = UnixStream::pair().context("创建 TUN 唤醒通道失败")?;
    rx.set_nonblocking(true)?;
    tx.set_nonblocking(true)?;
    Ok((
        rx,
        Arc::new(WakePipe {
            tx,
            gate: WakeControl::default(),
        }),
    ))
}

struct WakePipe {
    tx: UnixStream,
    gate: WakeControl,
}

#[cfg(target_os = "macos")]
const MAC_EGRESS_CHECK_INTERVAL: Duration = Duration::from_secs(2);

#[cfg(target_os = "macos")]
static MAC_EGRESS_ACTIVE: parking_lot::RwLock<Option<(u32, Option<u32>)>> =
    parking_lot::RwLock::new(None);
#[cfg(target_os = "macos")]
static MAC_EGRESS_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Return the live macOS physical egress interface indices `(v4, v6)` if active.
#[cfg(target_os = "macos")]
pub(crate) fn resolve_mac_egress(fallback_v4: u32, fallback_v6: Option<u32>) -> (u32, Option<u32>) {
    match *MAC_EGRESS_ACTIVE.read() {
        Some((v4, v6)) => (v4, v6),
        None => (fallback_v4, fallback_v6),
    }
}

/// Monotonic counter incremented whenever macOS physical default interface or gateway changes.
#[cfg(target_os = "macos")]
pub(crate) fn mac_egress_generation() -> u64 {
    MAC_EGRESS_GEN.load(std::sync::atomic::Ordering::Acquire)
}

#[cfg(target_os = "macos")]
struct MacRouteState {
    scoped_installed: Vec<String>,
    scoped_iface: String,
    scoped_gateway: String,
    scoped_v4_index: u32,
    scoped_v6_installed: Vec<String>,
    scoped_v6_iface: String,
    scoped_v6_gateway: String,
    scoped_v6_index: Option<u32>,
    ipv6_enabled: bool,
    last_check: Instant,
    notice: Option<String>,
    kill_guard: Option<crate::kill_guard::Guard>,
}

/// Cross-Unix TUN device (Linux `/dev/net/tun` or macOS `utun`).
pub struct UnixTunDevice {
    name: String,
    mtu: usize,
    fd: OwnedFd,
    wake_rx: UnixStream,
    wake: Arc<WakePipe>,
    /// Reusable read scratch buffer avoiding per-packet heap allocation in `try_recv_with`.
    rx_buf: Mutex<Vec<u8>>,
    #[cfg(target_os = "macos")]
    has_af_header: bool,
    #[cfg(target_os = "macos")]
    routes_installed: Vec<String>,
    /// Dynamic macOS `-ifscope` companions and active egress tracking (macOS 26+).
    #[cfg(target_os = "macos")]
    mac_state: Mutex<MacRouteState>,
    guard: OutboundGuard,
    #[cfg(target_os = "linux")]
    policy: linux_policy::Policy,
    /// Removes the policy rules if this process dies without dropping us.
    #[cfg(target_os = "linux")]
    kill_guard: Option<crate::kill_guard::Guard>,
}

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

        let families: &[&str] = if cfg.ipv6_enabled {
            &["-4", "-6"]
        } else {
            &["-4"]
        };
        let slot = linux_policy::preflight_for_families(families)?;
        let path = CString::new("/dev/net/tun")?;
        let fd = unsafe {
            libc::open(
                path.as_ptr(),
                libc::O_RDWR | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        ensure!(
            fd >= 0,
            "打开 /dev/net/tun 失败: {}（请确认内核已加载 tun 模块且具备 CAP_NET_ADMIN / root 权限）",
            std::io::Error::last_os_error()
        );

        // SAFETY: a successful open returned a new descriptor owned by this device.
        let owned = unsafe { OwnedFd::from_raw_fd(fd) };
        const IFF_TUN_EXCL: libc::c_short = 0x8000u16 as libc::c_short;
        let mut req = IfReq {
            name: [0; 16],
            flags: IFF_TUN | IFF_NO_PI | IFF_TUN_EXCL,
            _pad: [0; 22],
        };
        let name = linux_name::kernel_name(&cfg.name);
        req.name[..name.len()].copy_from_slice(name.as_bytes());

        let rc = unsafe { libc::ioctl(fd, TUNSETIFF as _, &mut req) };
        if rc < 0 {
            let err = std::io::Error::last_os_error();
            bail!("Linux TUNSETIFF 创建虚拟网卡失败: {err}");
        }

        let end = req.name.iter().position(|&b| b == 0).unwrap_or(16);
        let actual_name = String::from_utf8_lossy(&req.name[..end]).into_owned();

        let cidr = format!("{}/{}", cfg.ipv4_addr, cfg.ipv4_prefix);
        let mtu_str = cfg.mtu.to_string();
        let (wake_rx, wake) = wake_pair()?;
        let mut dev = Self {
            name: actual_name.clone(),
            mtu: usize::from(cfg.mtu),
            fd: owned,
            wake_rx,
            wake,
            rx_buf: Mutex::new(vec![0u8; usize::from(cfg.mtu) + 64]),
            guard: OutboundGuard::FwMark(linux_policy::MARK),
            policy: linux_policy::Policy::with_slot(slot),
            kill_guard: None,
        };

        run_cmd("ip", &["-4", "addr", "add", &cidr, "dev", &actual_name])?;
        if cfg.ipv6_enabled {
            let cidr = format!("{}/{}", cfg.ipv6_addr, cfg.ipv6_prefix);
            run_cmd(
                "ip",
                &["-6", "addr", "add", &cidr, "dev", &actual_name, "nodad"],
            )?;
        }
        run_cmd(
            "ip",
            &["link", "set", "dev", &actual_name, "mtu", &mtu_str, "up"],
        )?;

        dev.policy.install("-4", &actual_name, run_ip)?;
        if cfg.ipv6_enabled {
            dev.policy.install("-6", &actual_name, run_ip)?;
        }
        // The kernel drops the device and its routes with us; the two policy
        // rules would stay until the next start without this watcher.
        dev.kill_guard = crate::os_compat::find_in_path("ip").and_then(|ip| {
            let undo: Vec<_> = dev
                .policy
                .undo_commands()
                .into_iter()
                .map(|args| (ip.as_path(), args))
                .collect();
            crate::kill_guard::Guard::arm(&undo)
        });
        if dev.kill_guard.is_none() {
            tracing::warn!("TUN policy rules stay until the next start if this process is killed");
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

        // SAFETY: the socket was just created. Any later error must close it too.
        let owned = unsafe { OwnedFd::from_raw_fd(fd) };
        let mut info = CtlInfo {
            ctl_id: 0,
            ctl_name: [0; 96],
        };
        let ctrl = b"com.apple.net.utun_control";
        info.ctl_name[..ctrl.len()].copy_from_slice(ctrl);

        if unsafe { libc::ioctl(fd, CTLIOCGINFO, &mut info) } < 0 {
            let err = std::io::Error::last_os_error();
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
            bail!("连接 macOS utun 设备失败（请确认 root 权限）: {err}");
        }

        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFL);
            ensure!(
                flags >= 0
                    && libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) == 0
                    && libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) == 0,
                "无法将 utun 设为非阻塞或限制描述符继承"
            );
        }

        let mut name_buf = [0u8; 32];
        let mut name_len = name_buf.len() as libc::socklen_t;
        let rc = unsafe {
            libc::getsockopt(
                fd,
                SYSPROTO_CONTROL,
                UTUN_OPT_IFNAME,
                name_buf.as_mut_ptr().cast(),
                &mut name_len,
            )
        };
        ensure!(
            rc == 0 && name_len as usize <= name_buf.len() && name_buf[0] != 0,
            "无法读取 utun 接口名"
        );
        let end = name_buf
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(name_len as usize);
        let actual_name = String::from_utf8_lossy(&name_buf[..end]).into_owned();

        // Find the physical default interface and gateway before our routes hide
        // it; the stack pins its upstream sockets there so they skip the utun
        // routes. Reading both from one `route -n get` call avoids TOCTOU drift.
        let (physical, gateway) = macos_default_route(false)?;
        let physical_c = std::ffi::CString::new(physical.clone())?;
        let physical_index = unsafe { libc::if_nametoindex(physical_c.as_ptr()) };
        if physical_index == 0 {
            bail!("找不到物理网卡 {physical} 的接口编号，无法避免 TUN 回环");
        }
        // Validate the v6 prerequisite before modifying the v4 routes. A
        // v4-only host must not briefly take over IPv4 and then fail on IPv6.
        let v6_target = if cfg.ipv6_enabled {
            let (iface, gw) = macos_default_route(true)
                .context("找不到物理 IPv6 默认出口，无法安全接管 IPv6（未安装 IPv6 路由）")?;
            let iface_c = std::ffi::CString::new(iface.clone())?;
            let index = unsafe { libc::if_nametoindex(iface_c.as_ptr()) };
            ensure!(index != 0, "物理 IPv6 网卡 {iface} 接口编号无效");
            Some((iface, gw, index))
        } else {
            None
        };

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
        let (wake_rx, wake) = wake_pair()?;
        let mut dev = Self {
            name: actual_name.clone(),
            mtu: usize::from(cfg.mtu),
            fd: owned,
            wake_rx,
            wake,
            rx_buf: Mutex::new(vec![0u8; usize::from(cfg.mtu) + 64]),
            has_af_header: true,
            routes_installed: Vec::new(),
            mac_state: Mutex::new(MacRouteState {
                scoped_installed: Vec::new(),
                scoped_iface: physical.clone(),
                scoped_gateway: gateway.clone(),
                scoped_v4_index: physical_index,
                scoped_v6_installed: Vec::new(),
                scoped_v6_iface: v6_target
                    .as_ref()
                    .map(|(iface, _, _)| iface.clone())
                    .unwrap_or_default(),
                scoped_v6_gateway: v6_target
                    .as_ref()
                    .map(|(_, gw, _)| gw.clone())
                    .unwrap_or_default(),
                scoped_v6_index: v6_target.as_ref().map(|(_, _, idx)| *idx),
                ipv6_enabled: cfg.ipv6_enabled,
                last_check: Instant::now(),
                notice: None,
                kill_guard: None,
            }),
            guard: OutboundGuard::BoundInterface(physical_index),
        };
        // macOS 26 (Tahoe) validates `IP_BOUND_IF` connects against the
        // longest-prefix route match: once the split routes cover both halves
        // through the utun, a pinned upstream socket is judged unreachable
        // (ENETUNREACH) and every relayed flow dies. Installing the same
        // halves scoped to the physical interface keeps pinned traffic legal
        // while unpinned traffic still flows into the utun.
        for net in ["0.0.0.0/1", "128.0.0.0/1"] {
            run_cmd(
                "route",
                &["-n", "add", "-net", net, "-interface", &actual_name],
            )?;
            dev.routes_installed.push(net.to_owned());
            run_cmd(
                "route",
                &["-n", "add", "-net", net, &gateway, "-ifscope", &physical],
            )?;
            dev.mac_state.lock().scoped_installed.push(net.to_owned());
        }

        if let Some((v6_iface, v6_gateway, v6_index)) = v6_target {
            // Mirror the IPv4 `-ifscope` companions so `IPV6_BOUND_IF` connects
            // stay legal under macOS 26+ longest-prefix validation.
            for cmd in macos_ipv6_route_plan(&actual_name, cfg) {
                let args = cmd[1..].iter().map(String::as_str).collect::<Vec<_>>();
                run_cmd(&cmd[0], &args)?;
                if cmd[0] == "route" {
                    let net = cmd[5].clone();
                    dev.routes_installed.push(net.clone());
                    run_cmd(
                        "route",
                        &[
                            "-n",
                            "add",
                            "-inet6",
                            "-net",
                            &net,
                            &v6_gateway,
                            "-ifscope",
                            &v6_iface,
                        ],
                    )?;
                    dev.mac_state.lock().scoped_v6_installed.push(net);
                }
            }
            dev.guard = OutboundGuard::MacBoundInterfaces {
                v4: physical_index,
                v6: Some(v6_index),
            };
            *MAC_EGRESS_ACTIVE.write() = Some((physical_index, Some(v6_index)));
        } else {
            *MAC_EGRESS_ACTIVE.write() = Some((physical_index, None));
        }
        MAC_EGRESS_GEN.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        let rollback_cmds = {
            let state = dev.mac_state.lock();
            macos_scoped_kill_guard_commands(&state)
        };
        let guard = macos_arm_scoped_kill_guard(&rollback_cmds);
        if guard.is_none() && !rollback_cmds.is_empty() {
            tracing::warn!(
                "macOS TUN -ifscope companion routes may remain if this process is killed"
            );
        }
        dev.mac_state.lock().kill_guard = guard;
        Ok(dev)
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    pub fn open(_cfg: &TunConfig) -> Result<Self> {
        bail!("当前 Unix 平台不支持原生 TUN 设备")
    }
}

/// Interface and gateway of the current IPv4 or IPv6 default route, read
/// from a single `route -n get` call to avoid TOCTOU drift between fields.
#[cfg(target_os = "macos")]
fn macos_default_route(inet6: bool) -> Result<(String, String)> {
    let args: &[&str] = if inet6 {
        &["-n", "get", "-inet6", "default"]
    } else {
        &["-n", "get", "default"]
    };
    let out = crate::unix_command::system_tool("route", args, &[])
        .with_context(|| format!("执行 route {} 失败", args.join(" ")))?;
    ensure!(
        out.status.success(),
        "读取{}默认路由失败: {}",
        if inet6 { " IPv6 " } else { "" },
        String::from_utf8_lossy(&out.stderr).trim()
    );
    let text = String::from_utf8_lossy(&out.stdout);
    let iface = parse_route_get_interface(&text).with_context(|| {
        if inet6 {
            "IPv6 默认路由没有出口网卡，无法避免 TUN 回环"
        } else {
            "默认路由没有出口网卡，无法避免 TUN 回环"
        }
    })?;
    let gateway = parse_route_get_gateway(&text).with_context(|| {
        if inet6 {
            "IPv6 默认路由没有网关地址，无法安装物理网卡作用域路由"
        } else {
            "默认路由没有网关地址，无法安装物理网卡作用域路由"
        }
    })?;
    Ok((iface, gateway))
}

/// Parse and validate the physical IPv6 default interface from `route -n get`.
#[cfg(target_os = "macos")]
pub(crate) fn macos_default_v6_interface_from(text: &str) -> Option<String> {
    parse_route_get_interface(text)
}

/// Pull the `interface:` line out of `route -n get` output.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn parse_route_get_interface(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let value = line.trim().strip_prefix("interface:")?.trim();
        (!value.is_empty() && value != "lo0" && !value.starts_with("utun"))
            .then(|| value.to_owned())
    })
}

/// Pull the `gateway:` line out of `route -n get` output.
#[cfg(target_os = "macos")]
fn parse_route_get_gateway(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let value = line.trim().strip_prefix("gateway:")?.trim();
        (!value.is_empty()).then(|| value.to_owned())
    })
}

/// Install and rollback commands for the macOS split routes. The rollback
/// always includes the address family; an IPv6 route must never be deleted with
/// an IPv4 `route delete` command.
#[cfg(target_os = "macos")]
pub(crate) fn macos_ipv6_route_plan(name: &str, cfg: &TunConfig) -> Vec<Vec<String>> {
    let addr = cfg.ipv6_addr.to_string();
    let mut plan = vec![vec![
        "ifconfig".into(),
        name.into(),
        "inet6".into(),
        addr,
        "prefixlen".into(),
        cfg.ipv6_prefix.to_string(),
        "up".into(),
    ]];
    for net in ["::/1", "8000::/1"] {
        plan.push(vec![
            "route".into(),
            "-n".into(),
            "add".into(),
            "-inet6".into(),
            "-net".into(),
            net.into(),
            "-interface".into(),
            name.into(),
        ]);
    }
    plan
}

#[cfg(target_os = "macos")]
pub(crate) fn macos_installed_route_rollback(installed: &[String], name: &str) -> Vec<Vec<String>> {
    installed
        .iter()
        .rev()
        .map(|net| {
            vec![
                "route".into(),
                "-n".into(),
                "delete".into(),
                if net.contains(':') { "-inet6" } else { "-inet" }.into(),
                "-net".into(),
                net.clone(),
                "-interface".into(),
                name.into(),
            ]
        })
        .collect()
}

#[cfg(target_os = "macos")]
pub(crate) fn macos_scoped_route_rollback(installed: &[String], iface: &str) -> Vec<Vec<String>> {
    if iface.is_empty() {
        return Vec::new();
    }
    installed
        .iter()
        .rev()
        .map(|net| {
            vec![
                "route".into(),
                "-n".into(),
                "delete".into(),
                if net.contains(':') { "-inet6" } else { "-inet" }.into(),
                "-net".into(),
                net.clone(),
                "-ifscope".into(),
                iface.into(),
            ]
        })
        .collect()
}

#[cfg(target_os = "macos")]
fn macos_scoped_kill_guard_commands(state: &MacRouteState) -> Vec<Vec<String>> {
    let mut cmds = macos_scoped_route_rollback(&state.scoped_v6_installed, &state.scoped_v6_iface);
    cmds.extend(macos_scoped_route_rollback(
        &state.scoped_installed,
        &state.scoped_iface,
    ));
    cmds
}

#[cfg(target_os = "macos")]
fn macos_arm_scoped_kill_guard(commands: &[Vec<String>]) -> Option<crate::kill_guard::Guard> {
    if commands.is_empty() {
        return None;
    }
    let route = crate::os_compat::find_in_path("route")?;
    let undo: Vec<_> = commands
        .iter()
        .filter(|cmd| cmd.len() > 1)
        .map(|cmd| (route.as_path(), cmd[1..].to_vec()))
        .collect();
    if undo.is_empty() {
        return None;
    }
    crate::kill_guard::Guard::arm(&undo)
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn run_cmd(bin: &str, args: &[&str]) -> Result<()> {
    let out = crate::unix_command::system_tool(bin, args, &[])
        .with_context(|| format!("执行 {bin} {args:?} 失败"))?;
    ensure!(
        out.status.success(),
        "{bin} {args:?} 返回错误: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(())
}

#[cfg(target_os = "linux")]
fn run_ip(args: &[String]) -> Result<()> {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_cmd("ip", &refs)
}

impl Drop for UnixTunDevice {
    fn drop(&mut self) {
        #[cfg(target_os = "linux")]
        {
            // Stop the watcher first so it can never undo a later start.
            if let Some(guard) = self.kill_guard.take() {
                guard.disarm();
            }
            self.policy.rollback(run_ip);
        }
        #[cfg(target_os = "macos")]
        {
            *MAC_EGRESS_ACTIVE.write() = None;
            MAC_EGRESS_GEN.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            for cmd in macos_installed_route_rollback(&self.routes_installed, &self.name) {
                let args: Vec<&str> = cmd[1..].iter().map(String::as_str).collect();
                let _ = run_cmd(&cmd[0], &args);
            }
            let guard = {
                let mut state = self.mac_state.lock();
                for cmd in
                    macos_scoped_route_rollback(&state.scoped_v6_installed, &state.scoped_v6_iface)
                {
                    let args: Vec<&str> = cmd[1..].iter().map(String::as_str).collect();
                    let _ = run_cmd(&cmd[0], &args);
                }
                for cmd in macos_scoped_route_rollback(&state.scoped_installed, &state.scoped_iface)
                {
                    let args: Vec<&str> = cmd[1..].iter().map(String::as_str).collect();
                    let _ = run_cmd(&cmd[0], &args);
                }
                state.kill_guard.take()
            };
            if let Some(guard) = guard {
                guard.disarm();
            }
        }
        // The owned descriptor closes after route cleanup. Its transient interface
        // and all addresses assigned to it disappear together.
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

    fn displaced(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            let (
                should_check,
                old_v4_iface,
                old_v4_gw,
                old_v4_idx,
                old_v6_iface,
                old_v6_gw,
                old_v6_idx,
                ipv6_enabled,
            ) = {
                let mut state = self.mac_state.lock();
                if state.last_check.elapsed() < MAC_EGRESS_CHECK_INTERVAL {
                    return false;
                }
                state.last_check = Instant::now();
                (
                    true,
                    state.scoped_iface.clone(),
                    state.scoped_gateway.clone(),
                    state.scoped_v4_index,
                    state.scoped_v6_iface.clone(),
                    state.scoped_v6_gateway.clone(),
                    state.scoped_v6_index,
                    state.ipv6_enabled,
                )
            };
            if should_check {
                let mut changed = false;
                let mut new_v4_idx = old_v4_idx;
                let mut new_v6_idx = old_v6_idx;
                if let Ok((iface, gw)) = macos_default_route(false) {
                    if iface != old_v4_iface || gw != old_v4_gw {
                        if let Ok(c) = std::ffi::CString::new(iface.clone()) {
                            let idx = unsafe { libc::if_nametoindex(c.as_ptr()) };
                            if idx != 0 {
                                for net in ["0.0.0.0/1", "128.0.0.0/1"] {
                                    if iface == old_v4_iface {
                                        if run_cmd(
                                            "route",
                                            &[
                                                "-n", "change", "-inet", "-net", net, &gw,
                                                "-ifscope", &iface,
                                            ],
                                        )
                                        .is_err()
                                        {
                                            let _ = run_cmd(
                                                "route",
                                                &[
                                                    "-n",
                                                    "delete",
                                                    "-inet",
                                                    "-net",
                                                    net,
                                                    "-ifscope",
                                                    &old_v4_iface,
                                                ],
                                            );
                                            let _ = run_cmd(
                                                "route",
                                                &[
                                                    "-n", "add", "-net", net, &gw, "-ifscope",
                                                    &iface,
                                                ],
                                            );
                                        }
                                    } else {
                                        if run_cmd(
                                            "route",
                                            &["-n", "add", "-net", net, &gw, "-ifscope", &iface],
                                        )
                                        .is_err()
                                        {
                                            let _ = run_cmd(
                                                "route",
                                                &[
                                                    "-n", "change", "-inet", "-net", net, &gw,
                                                    "-ifscope", &iface,
                                                ],
                                            );
                                        }
                                        let _ = run_cmd(
                                            "route",
                                            &[
                                                "-n",
                                                "delete",
                                                "-inet",
                                                "-net",
                                                net,
                                                "-ifscope",
                                                &old_v4_iface,
                                            ],
                                        );
                                    }
                                }
                                let mut state = self.mac_state.lock();
                                state.scoped_iface = iface.clone();
                                state.scoped_gateway = gw.clone();
                                state.scoped_v4_index = idx;
                                state.notice = Some(format!(
                                    "macOS TUN physical egress switched to {iface} (gw {gw}, ifIndex {idx})"
                                ));
                                new_v4_idx = idx;
                                changed = true;
                            }
                        }
                    }
                }
                if ipv6_enabled {
                    if let Ok((iface6, gw6)) = macos_default_route(true) {
                        if iface6 != old_v6_iface || gw6 != old_v6_gw {
                            if let Ok(c) = std::ffi::CString::new(iface6.clone()) {
                                let idx6 = unsafe { libc::if_nametoindex(c.as_ptr()) };
                                if idx6 != 0 {
                                    for net in ["::/1", "8000::/1"] {
                                        if iface6 == old_v6_iface {
                                            if run_cmd(
                                                "route",
                                                &[
                                                    "-n", "change", "-inet6", "-net", net, &gw6,
                                                    "-ifscope", &iface6,
                                                ],
                                            )
                                            .is_err()
                                            {
                                                let _ = run_cmd(
                                                    "route",
                                                    &[
                                                        "-n",
                                                        "delete",
                                                        "-inet6",
                                                        "-net",
                                                        net,
                                                        "-ifscope",
                                                        &old_v6_iface,
                                                    ],
                                                );
                                                let _ = run_cmd(
                                                    "route",
                                                    &[
                                                        "-n", "add", "-inet6", "-net", net, &gw6,
                                                        "-ifscope", &iface6,
                                                    ],
                                                );
                                            }
                                        } else {
                                            if run_cmd(
                                                "route",
                                                &[
                                                    "-n", "add", "-inet6", "-net", net, &gw6,
                                                    "-ifscope", &iface6,
                                                ],
                                            )
                                            .is_err()
                                            {
                                                let _ = run_cmd(
                                                    "route",
                                                    &[
                                                        "-n", "change", "-inet6", "-net", net,
                                                        &gw6, "-ifscope", &iface6,
                                                    ],
                                                );
                                            }
                                            if !old_v6_iface.is_empty() {
                                                let _ = run_cmd(
                                                    "route",
                                                    &[
                                                        "-n",
                                                        "delete",
                                                        "-inet6",
                                                        "-net",
                                                        net,
                                                        "-ifscope",
                                                        &old_v6_iface,
                                                    ],
                                                );
                                            }
                                        }
                                    }
                                    let mut state = self.mac_state.lock();
                                    state.scoped_v6_iface = iface6;
                                    state.scoped_v6_gateway = gw6;
                                    state.scoped_v6_index = Some(idx6);
                                    new_v6_idx = Some(idx6);
                                    changed = true;
                                }
                            }
                        }
                    }
                }
                if changed {
                    *MAC_EGRESS_ACTIVE.write() = Some((new_v4_idx, new_v6_idx));
                    MAC_EGRESS_GEN.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                    let rollback_cmds = {
                        let state = self.mac_state.lock();
                        macos_scoped_kill_guard_commands(&state)
                    };
                    let next_guard = macos_arm_scoped_kill_guard(&rollback_cmds);
                    let prev_guard = {
                        let mut state = self.mac_state.lock();
                        std::mem::replace(&mut state.kill_guard, next_guard)
                    };
                    if let Some(prev) = prev_guard {
                        prev.disarm();
                    }
                }
            }
        }
        false
    }

    fn take_egress_notice(&self) -> Option<String> {
        #[cfg(target_os = "macos")]
        {
            self.mac_state.lock().notice.take()
        }
        #[cfg(not(target_os = "macos"))]
        None
    }

    fn try_recv(&self) -> Result<Option<Vec<u8>>> {
        // Not zeroed first: this runs for every packet, at up to the jumbo MTU.
        let mut buf = Vec::<u8>::with_capacity(self.mtu + 64);
        let n = unsafe { libc::read(self.fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.capacity()) };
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
        // SAFETY: the kernel wrote the first `n` bytes of the spare capacity.
        unsafe { buf.set_len(n as usize) };
        #[cfg(target_os = "macos")]
        if self.has_af_header {
            if buf.len() <= 4 {
                return Ok(None);
            }
            buf.drain(..4);
        }
        Ok(Some(buf))
    }

    fn try_recv_with(&self, f: &mut dyn FnMut(&[u8])) -> Result<bool> {
        let mut buf = self.rx_buf.lock();
        let needed = self.mtu + 64;
        if buf.len() < needed {
            buf.resize(needed, 0);
        }
        let n = unsafe { libc::read(self.fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
        if n < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::WouldBlock {
                return Ok(false);
            }
            return Err(err.into());
        }
        if n == 0 {
            return Ok(false);
        }
        let len = n as usize;
        #[cfg(target_os = "macos")]
        if self.has_af_header {
            if len <= 4 {
                return Ok(false);
            }
            f(&buf[4..len]);
            return Ok(true);
        }
        f(&buf[..len]);
        Ok(true)
    }

    fn wait_readable(&self, timeout: Duration) {
        if self.wake.gate.begin_sleep() {
            return;
        }
        let mut fds = [self.fd.as_raw_fd(), self.wake_rx.as_raw_fd()].map(|fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        });
        let ms = timeout.as_millis().min(i32::MAX as u128) as i32;
        unsafe {
            let _ = libc::poll(fds.as_mut_ptr(), 2, ms);
        }
        if fds[1].revents != 0 {
            let mut drain = [0u8; 64];
            while matches!((&self.wake_rx).read(&mut drain), Ok(n) if n == drain.len()) {}
        }
        self.wake.gate.end_sleep();
    }

    fn waker(&self) -> Waker {
        let wake = Arc::clone(&self.wake);
        Arc::new(move || {
            wake.gate.signal(|| {
                let _ = (&wake.tx).write(&[1]);
            });
        })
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
        let written =
            unsafe { libc::write(self.fd.as_raw_fd(), slice.as_ptr().cast(), slice.len()) };
        checked_write(written, slice.len()).context("写入 TUN 设备失败")
    }
}

/// Reject a short write rather than silently dropping part of a packet.
/// `Ok(len)` is only success when the whole framed packet reached the kernel.
fn checked_write(len: isize, expected: usize) -> anyhow::Result<()> {
    anyhow::ensure!(
        len >= 0 && len as usize == expected,
        "TUN 写入不完整: 期望 {expected} 字节，实际 {len}"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{checked_write, parse_route_get_interface};

    #[test]
    fn partial_tun_write_is_reported() {
        assert!(checked_write(64, 64).is_ok());
        assert!(checked_write(63, 64).is_err());
        assert!(checked_write(-1, 64).is_err());
    }

    #[test]
    fn route_get_output_yields_physical_interface() {
        let text = "   route to: default\ndestination: default\n       mask: default\n    gateway: 192.168.1.1\n  interface: en0\n      flags: <UP,GATEWAY,DONE,STATIC,PRCLONING>\n";
        assert_eq!(parse_route_get_interface(text).as_deref(), Some("en0"));
        // Our own utun must never be chosen as the bypass interface.
        assert_eq!(parse_route_get_interface("  interface: utun4\n"), None);
        assert_eq!(parse_route_get_interface("gateway: 10.0.0.1\n"), None);
        assert_eq!(parse_route_get_interface("interface: lo0\n"), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn route_get_output_yields_gateway_and_scoped_rollback() {
        use super::{macos_scoped_route_rollback, parse_route_get_gateway};
        let text = "   route to: default\ndestination: default\n    gateway: 172.16.255.1\n  interface: en0\n";
        assert_eq!(
            parse_route_get_gateway(text).as_deref(),
            Some("172.16.255.1")
        );
        assert_eq!(parse_route_get_gateway("  interface: en0\n"), None);
        let rollback =
            macos_scoped_route_rollback(&["0.0.0.0/1".to_owned(), "128.0.0.0/1".to_owned()], "en0");
        assert_eq!(rollback.len(), 2);
        // Reverse order, always scoped to the physical interface.
        assert_eq!(rollback[0][5], "128.0.0.0/1");
        assert_eq!(rollback[0][6..], ["-ifscope", "en0"]);
        assert_eq!(rollback[1][5], "0.0.0.0/1");
        let rollback6 =
            macos_scoped_route_rollback(&["::/1".to_owned(), "8000::/1".to_owned()], "en0");
        assert_eq!(rollback6[0][3], "-inet6");
        assert_eq!(rollback6[0][5], "8000::/1");
        assert_eq!(rollback6[0][6..], ["-ifscope", "en0"]);
    }
}
