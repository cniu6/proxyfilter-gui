//! L5: Cross-platform Layer-3 Virtual TUN Engine (`wintun.dll` on Windows 7–11
//! x64/ARM64/x86, `/dev/net/tun` on Linux, `utun` on macOS) + `smoltcp 0.14`
//! user-space IPv4/IPv6 TCP+UDP stack.

pub mod buffer;
#[cfg(windows)]
pub(crate) static PF_FULL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
#[cfg(windows)]
pub(crate) static PF_LOST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub mod device;
pub(crate) mod eim;
pub(crate) mod fragments;
pub(crate) mod icmp;
#[cfg(test)]
mod ipv6_tests;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod nat_table;
#[cfg_attr(not(windows), allow(dead_code))]
mod polling;
pub mod stack;
pub(crate) mod system_dns;
#[cfg(windows)]
mod system_stack;
#[cfg(unix)]
pub(crate) mod unix_tun;
pub(crate) mod upstream;
#[cfg(windows)]
pub(crate) mod windows_egress;
#[cfg(windows)]
mod windows_wintun;

/// Delete the proxy bypass routes a killed Windows TUN run left.
#[cfg(windows)]
pub(crate) fn undo_saved_bypass_routes() -> bool {
    crate::kernel_routes::windows::undo_list(windows_wintun::SAVED_BYPASS)
}

use crate::os_compat::{assess_engine, probe_host, ReadinessLevel};
use crate::{EngineCapabilities, EngineContext, EngineStatus, TrafficEngine};
use anyhow::{bail, ensure, Context, Result};
use arc_swap::ArcSwap;
use device::{TunConfig, TunDevice};
use parking_lot::Mutex;
use proxyfilter_core::issue::Issue;
use proxyfilter_core::{EngineMode, ImplementationStage, MemLogCategory, MemLogLevel};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use tokio::sync::watch;

/// Read-only IPv6 default-route capability probe, shared by the startup gate
/// and the macOS installer. It never changes host state.
#[cfg(target_os = "macos")]
pub(crate) fn has_usable_ipv6_default_route() -> bool {
    use std::process::Command;
    let Ok(out) = Command::new("route")
        .args(["-n", "get", "-inet6", "default"])
        .output()
    else {
        return false;
    };
    out.status.success()
        && unix_tun::macos_default_v6_interface_from(&String::from_utf8_lossy(&out.stdout))
            .is_some()
}

/// Honest, non-mutating capability check for IPv6 TUN takeover. It never loads
/// drivers or changes host state; it only decides whether an explicit opt-in
/// may proceed to the platform installer (which itself rechecks and rolls back).
pub(crate) fn platform_ipv6_capable() -> bool {
    #[cfg(windows)]
    {
        // Wintun loads and route discovery happen in open(); here we only gate
        // unsupported OS builds. The installer fails closed if no physical v6
        // default route exists.
        cfg!(target_os = "windows")
    }
    #[cfg(target_os = "linux")]
    {
        // Linux policy routing for v6 needs the kernel's ipv6 stack and the
        // `ip -6` tool. `TunConfig` installation will fail and roll back if the
        // kernel refuses. We check the userspace tool presence read-only.
        std::path::Path::new("/proc/net/if_inet6").exists()
            && crate::os_compat::find_in_path("ip").is_some()
    }
    #[cfg(target_os = "macos")]
    {
        // utun speaks v6, but only a real, non-loopback IPv6 default route may
        // be taken over. Check the host read-only; the installer rechecks and
        // rolls back if the route disappears before it can be configured.
        has_usable_ipv6_default_route()
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        false
    }
}

/// Whether the explicit IPv6 opt-in requests host IPv6 route installation.
/// The smoltcp stack understands IPv6 in either case; only this flag installs
/// host routes and therefore changes what the OS sends to the TUN adapter.
pub(crate) fn ipv6_routes_requested(cfg: &TunConfig) -> bool {
    cfg.ipv6_enabled
}

/// Filter upstream bypass IPs by the active families. The old (v4-only)
/// configuration must not pick up newly configured v6 nodes just because the
/// stack's address pool contains an IPv6 entry.
pub(crate) fn filter_bypass_ips(ips: impl IntoIterator<Item = IpAddr>, ipv6: bool) -> Vec<IpAddr> {
    let mut out = Vec::new();
    for raw in ips {
        let ip = raw.to_canonical();
        if (ipv6 || ip.is_ipv4()) && !out.contains(&ip) {
            out.push(ip);
        }
    }
    out
}

struct RunningTun {
    ctx_swap: Arc<ArcSwap<EngineContext>>,
    device: Arc<dyn TunDevice>,
    last_bypass_sig: Mutex<Vec<(String, u16)>>,
    bypass_sync_gen: Arc<AtomicU64>,
    shutdown: watch::Sender<bool>,
    thread: JoinHandle<()>,
    /// Why the stack loop gave up on its own, if it did.
    fault: Arc<OnceLock<Issue>>,
    adapter_name: String,
    /// Built-in resolver for DNS captured in the tunnel; unpublished on stop.
    _dns: Option<crate::dns::DnsRuntime>,
    /// The system's DNS pointed at that resolver, when asked for.
    system_dns: Arc<Mutex<Option<system_dns::SystemDns>>>,
}

struct ReleaseOnExit(Arc<Mutex<Option<system_dns::SystemDns>>>);

impl Drop for ReleaseOnExit {
    fn drop(&mut self) {
        let _released = self.0.lock().take();
    }
}

/// Real Layer-3 virtual TUN engine with dynamic signed driver loading and `smoltcp 0.14`.
pub struct TunEngine {
    state: Mutex<Option<RunningTun>>,
}

impl Default for TunEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl TunEngine {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(None),
        }
    }

    /// Point the system's DNS at the tunnel's resolver when the profile asks
    /// for it. `Ok(None)` leaves the system as it was.
    fn take_over_system_dns(
        ctx: &EngineContext,
        adapter: &str,
        resolver_running: bool,
    ) -> Result<Option<system_dns::SystemDns>> {
        let dns = ctx.dns_cfg.load();
        if !(resolver_running && dns.takes_over_system_dns()) {
            system_dns::SystemDns::clear(adapter);
            return Ok(None);
        }
        let (v4, v6) = system_dns::resolver_addresses(&dns.server, ctx.tun_ipv6)?;
        // Windows blocks port 53 outside the tunnel. Local proxy cores keep
        // asking their own servers: they are exempt from the tunnel already,
        // and a blocked lookup would cut them off.
        let cores: Vec<String> = if cfg!(windows) && dns.auto_exempt_proxy_cores {
            crate::process::list_running_processes()
                .into_iter()
                .filter(|p| {
                    p.is_proxy_core
                        || dns
                            .exempt_process_names
                            .iter()
                            .any(|name| proxyfilter_core::same_program(&p.name, name))
                })
                .map(|p| p.path)
                .collect()
        } else {
            Vec::new()
        };
        system_dns::SystemDns::apply(adapter, v4, v6, &cores)
            .context("接管系统 DNS 失败，可在防护页关闭该开关")
            .map(Some)
    }

    fn verify_prerequisites(ctx: &EngineContext) -> Result<()> {
        let env = probe_host(None);
        let readiness = assess_engine(EngineMode::Tun, &env);
        match readiness.level {
            ReadinessLevel::Ready => {}
            _ => {
                if let Some(hint) = readiness.search_hint {
                    bail!("TUN 虚拟网卡未就绪：{}（{}）", readiness.reason, hint);
                }
                bail!("TUN 虚拟网卡未就绪：{}", readiness.reason);
            }
        }
        // IPv6 capability is checked separately and honestly: the generic TUN
        // readiness check only covers the v4 device. Platforms must not claim
        // IPv6 readiness when they cannot discover a physical v6 gateway.
        if ctx.tun_ipv6 && !platform_ipv6_capable() {
            bail!("当前平台或主机缺少 IPv6 TUN 接管能力（需物理 IPv6 默认出口与 IPv6 路由支持）；未安装任何 IPv6 路由");
        }
        Ok(())
    }

    fn bypass_signature(ctx: &EngineContext) -> Vec<(String, u16)> {
        let mut sig: Vec<(String, u16)> = ctx
            .rules
            .snapshot()
            .proxies()
            .into_iter()
            .map(|node| {
                let host = node
                    .host
                    .strip_prefix('[')
                    .and_then(|h| h.strip_suffix(']'))
                    .unwrap_or(&node.host)
                    .to_ascii_lowercase();
                (host, node.port)
            })
            .collect();
        sig.sort();
        sig.dedup();
        sig
    }

    fn collect_bypass_ips(ctx: &EngineContext) -> Vec<IpAddr> {
        let mut ips = Vec::new();
        for node in ctx.rules.snapshot().proxies() {
            let host = node
                .host
                .strip_prefix('[')
                .and_then(|h| h.strip_suffix(']'))
                .unwrap_or(&node.host);
            if let Ok(ip) = host.parse::<IpAddr>() {
                let ip = ip.to_canonical();
                if !ips.contains(&ip) {
                    ips.push(ip);
                }
            } else if let Some(addrs) = lookup_node(&node, host) {
                for addr in addrs.into_iter().take(4) {
                    let ip = addr.ip().to_canonical();
                    if !ips.contains(&ip) {
                        ips.push(ip);
                    }
                }
            }
        }
        // A v4-only config never gets v6 bypasses. This keeps the old
        // takeover scope byte-for-byte when the opt-in is absent.
        filter_bypass_ips(ips, ctx.tun_ipv6)
    }

    fn open_platform_device(cfg: &TunConfig) -> Result<Arc<dyn TunDevice>> {
        #[cfg(windows)]
        {
            Ok(Arc::new(windows_wintun::WintunDevice::open(cfg)?))
        }
        #[cfg(unix)]
        {
            Ok(Arc::new(unix_tun::UnixTunDevice::open(cfg)?))
        }
        #[cfg(not(any(windows, unix)))]
        {
            let _ = cfg;
            bail!("当前操作系统不支持 TUN 虚拟网卡")
        }
    }
}

/// IPv4 addresses of every other adapter.
fn addresses_in_use(own: &str) -> Vec<std::net::Ipv4Addr> {
    crate::nic::list_system_interfaces()
        .into_iter()
        .filter(|nic| nic.name != own && nic.friendly_name != own)
        .flat_map(|nic| nic.ipv4)
        .filter_map(|text| text.split(['/', '%']).next()?.parse().ok())
        .collect()
}

/// A node's server address with the DNS the profile chose, so starting the
/// tunnel does not ask the system resolver behind its back.
fn lookup_node(node: &proxyfilter_core::ProxyNode, host: &str) -> Option<Vec<SocketAddr>> {
    // The caller may already be inside a runtime, which cannot block on one.
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .ok()?
                    .block_on(crate::dns::resolve_node(node, host, node.port))
                    .ok()
            })
            .join()
            .ok()
            .flatten()
    })
}

impl Drop for TunEngine {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

impl TrafficEngine for TunEngine {
    fn mode(&self) -> EngineMode {
        EngineMode::Tun
    }

    fn name(&self) -> &'static str {
        "TUN 虚拟网卡 + smoltcp 用户态协议栈"
    }

    fn stage(&self) -> ImplementationStage {
        if cfg!(any(windows, target_os = "linux", target_os = "macos")) {
            ImplementationStage::Real
        } else {
            ImplementationStage::PreRegisteredStub
        }
    }

    fn capabilities(&self) -> EngineCapabilities {
        EngineCapabilities {
            tcp: cfg!(any(windows, target_os = "linux", target_os = "macos")),
            udp: cfg!(any(windows, target_os = "linux", target_os = "macos")),
            process_attribution: cfg!(any(windows, target_os = "linux", target_os = "macos")),
            requires_admin: true,
            requires_driver: cfg!(windows),
        }
    }

    fn status(&self) -> EngineStatus {
        match self.state.lock().as_ref() {
            Some(run) if run.thread.is_finished() => EngineStatus::Degraded,
            Some(_) => EngineStatus::Running,
            None => EngineStatus::Stopped,
        }
    }

    fn fault(&self) -> Option<Issue> {
        self.state.lock().as_ref()?.fault.get().copied()
    }

    fn prepare(&self, ctx: Arc<EngineContext>) -> Result<()> {
        ensure!(self.state.lock().is_none(), "TUN 虚拟网卡已在运行");
        Self::verify_prerequisites(&ctx)
    }

    fn start(&self, ctx: Arc<EngineContext>) -> Result<()> {
        let mut guard = self.state.lock();
        ensure!(guard.is_none(), "TUN 虚拟网卡已在运行");
        Self::verify_prerequisites(&ctx)?;

        let bypass_ips = Self::collect_bypass_ips(&ctx);
        let mut cfg =
            TunConfig::from_engine_params(&ctx.tun_name, ctx.tun_mtu, bypass_ips, ctx.tun_ipv6);
        cfg.buffer = ctx.protection.load().tun_buffer.clone();
        cfg.ipv4_addr = device::free_tun_ipv4(&addresses_in_use(&cfg.name))
            .context("备用的 TUN 网卡地址都被其他网卡占用")?;
        device::set_active_tun_ipv4(cfg.ipv4_addr);
        debug_assert_eq!(
            ipv6_routes_requested(&cfg),
            ctx.tun_ipv6,
            "IPv6 opt-in must be the sole source of route installation"
        );
        let device = Self::open_platform_device(&cfg)?;
        let device_ref = Arc::clone(&device);
        let initial_sig = Self::bypass_signature(&ctx);
        let bypass_sync_gen = Arc::new(AtomicU64::new(0));
        cfg.outbound_guard = device.outbound_guard();
        let adapter_name = device.name().to_owned();

        let ctx_swap = Arc::new(ArcSwap::from(Arc::clone(&ctx)));
        let worker_ctx = Arc::clone(&ctx_swap);
        let (shutdown, rx) = watch::channel(false);
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<()>>(1);
        let cfg_worker = cfg.clone();
        let fault = Arc::new(OnceLock::new());
        let gave_up = Arc::clone(&fault);
        let capture = ctx.loop_guard.capture(cfg.outbound_guard);

        // Filled once the resolver runs; released when the stack stops, for
        // whatever reason, so that DNS is never left pointing at nobody.
        let system_dns = Arc::new(Mutex::new(None));
        let release_dns = ReleaseOnExit(Arc::clone(&system_dns));

        let thread = thread::Builder::new()
            .name("tun-smoltcp-worker".into())
            .spawn(move || {
                let _capture = capture;
                let _release_dns = release_dns;
                // The global DNS sends its queries past the tunnel too.
                let _outbound = crate::dns::OutboundScope::enter(cfg_worker.outbound_guard);
                // This thread spends its life in the blocking smoltcp loop and
                // never drives the runtime, so upstream tasks need their own
                // workers; a current-thread runtime would never poll them.
                let workers = std::thread::available_parallelism().map_or(4, |n| n.get().clamp(4, 8));
                let runtime = match tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(
                        std::env::var("PF_WORKERS")
                            .ok()
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(workers),
                    )
                    .thread_name("tun-upstream")
                    .enable_all()
                    .max_blocking_threads(16)
                    .build()
                {
                    Ok(rt) => rt,
                    Err(err) => {
                        let _ = ready_tx.send(Err(err.into()));
                        return;
                    }
                };
                if ready_tx.send(Ok(())).is_ok() {
                    let handle = runtime.handle().clone();
                    #[cfg(windows)]
                    let issue = match system_stack::SystemTcpRelay::bind(
                        &cfg_worker,
                        Arc::clone(&worker_ctx.load().loop_guard),
                    ) {
                        Ok(relay) => {
                            worker_ctx.load().telemetry.mem_logs().push(
                                MemLogLevel::Info,
                                MemLogCategory::Engine,
                                "tun",
                                "Windows TUN using kernel System Stack TCP relay",
                            );
                            system_stack::run_system_loop(
                                device, cfg_worker, worker_ctx, rx, handle, relay,
                            )
                        }
                        Err(err) => {
                            tracing::warn!(%err, "System Stack TCP relay unavailable; falling back to smoltcp");
                            worker_ctx.load().telemetry.mem_logs().push(
                                MemLogLevel::Warn,
                                MemLogCategory::Engine,
                                "tun",
                                format!("System Stack unavailable, using smoltcp fallback: {err}"),
                            );
                            // Keep a dynamic WFP UDP permit session alive so Windows Firewall
                            // does not block Full-Cone EIF replies on the smoltcp fallback.
                            let _wfp_udp = match crate::wfp::windows_wfp::WfpSession::admit_relay_ports(&[]) {
                                Ok(session) => Some(session),
                                Err(wfp_err) => {
                                    tracing::warn!(
                                        err = %wfp_err,
                                        "failed to install WFP UDP permit for smoltcp fallback"
                                    );
                                    None
                                }
                            };
                            stack::run_stack_loop(device, cfg_worker, worker_ctx, rx, handle)
                        }
                    };
                    #[cfg(not(windows))]
                    let issue = stack::run_stack_loop(device, cfg_worker, worker_ctx, rx, handle);
                    if let Some(issue) = issue {
                        let _ = gave_up.set(issue);
                    }
                }
                runtime.shutdown_timeout(Duration::from_secs(1));
            })?;

        ready_rx.recv().context("TUN 协议栈线程初始化失败")??;

        // Captured port-53 traffic is answered here. Published only now that the
        // device is up; failure tears the adapter down through the worker's shutdown.
        let dns = {
            let dns_cfg = ctx.dns_cfg.load_full();
            if dns_cfg.server.enabled {
                match crate::dns::DnsRuntime::start(
                    &dns_cfg.server,
                    ctx.tun_ipv6,
                    cfg.outbound_guard,
                    None,
                ) {
                    Ok(runtime) => Some(runtime),
                    Err(err) => {
                        let _ = shutdown.send(true);
                        let _ = thread.join();
                        return Err(err);
                    }
                }
            } else {
                None
            }
        };

        match Self::take_over_system_dns(&ctx, &adapter_name, dns.is_some()) {
            Ok(held) => *system_dns.lock() = held,
            Err(err) => {
                let _ = shutdown.send(true);
                let _ = thread.join();
                return Err(err);
            }
        }

        ctx.telemetry.mem_logs().push(
            MemLogLevel::Info,
            MemLogCategory::Engine,
            "tun",
            format!(
                "Started TUN adapter '{adapter_name}' (MTU {}, IPv4 {}/{}, {} bypass routes)",
                cfg.mtu,
                cfg.ipv4_addr,
                cfg.ipv4_prefix,
                cfg.bypass_ips.len()
            ),
        );

        *guard = Some(RunningTun {
            ctx_swap,
            device: device_ref,
            last_bypass_sig: Mutex::new(initial_sig),
            bypass_sync_gen,
            shutdown,
            thread,
            fault,
            adapter_name,
            _dns: dns,
            system_dns,
        });
        Ok(())
    }

    fn replace_context(&self, ctx: Arc<EngineContext>) -> Result<()> {
        let guard = self.state.lock();
        let running = guard.as_ref().context("TUN 虚拟网卡尚未启动")?;
        ensure!(!running.thread.is_finished(), "TUN 工作线程已退出");
        running.ctx_swap.store(Arc::clone(&ctx));
        let next_sig = Self::bypass_signature(&ctx);
        let changed = {
            let mut last = running.last_bypass_sig.lock();
            if *last == next_sig {
                false
            } else {
                *last = next_sig;
                true
            }
        };
        if changed {
            let my_gen = running
                .bypass_sync_gen
                .fetch_add(1, Ordering::AcqRel)
                .wrapping_add(1);
            let sync_gen = Arc::clone(&running.bypass_sync_gen);
            let weak_device = Arc::downgrade(&running.device);
            let _ = thread::Builder::new()
                .name("tun-bypass-sync".into())
                .spawn(move || {
                    let ips = Self::collect_bypass_ips(&ctx);
                    if sync_gen.load(Ordering::Acquire) != my_gen {
                        return;
                    }
                    if let Some(device) = weak_device.upgrade() {
                        device.sync_bypass_ips(&ips);
                    }
                });
        }
        Ok(())
    }

    fn stop(&self) -> Result<()> {
        let Some(running) = self.state.lock().take() else {
            return Ok(());
        };
        running.bypass_sync_gen.fetch_add(1, Ordering::AcqRel);
        // Before the tunnel goes: nothing must still be sent to its resolver.
        drop(ReleaseOnExit(running.system_dns));
        let telemetry = running.ctx_swap.load().telemetry.clone();
        let name = running.adapter_name;
        let _ = running.shutdown.send(true);
        if running.thread.join().is_err() {
            telemetry.mem_logs().push(
                MemLogLevel::Error,
                MemLogCategory::Error,
                "tun",
                format!("TUN worker thread exited abnormally ({name})"),
            );
            bail!("TUN 协议栈线程异常退出");
        }
        telemetry.mem_logs().push(
            MemLogLevel::Info,
            MemLogCategory::Engine,
            "tun",
            format!("Stopped TUN adapter '{name}' and restored routes"),
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxyfilter_core::{
        AdvancedProtectionConfig, DnsAndLeakConfig, ProxyNode, ProxyProtocol, RuleAction,
        RuleEngine, TelemetryStore,
    };

    fn make_ctx(nodes: Vec<ProxyNode>) -> EngineContext {
        EngineContext {
            rules: Arc::new(RuleEngine::new(Vec::new(), nodes, RuleAction::Direct)),
            telemetry: Arc::new(TelemetryStore::default()),
            loop_guard: Arc::new(crate::LoopGuard::default()),
            dns_cfg: Arc::new(ArcSwap::from_pointee(DnsAndLeakConfig::default())),
            protection: Arc::new(ArcSwap::from_pointee(AdvancedProtectionConfig::default())),
            mixed_listen_addr: "127.0.0.1:0".into(),
            tun_name: "ProxyFilterTUN".into(),
            tun_mtu: 9000,
            tun_ipv6: false,
            port: None,
            stack: crate::StackOptions::default(),
        }
    }

    fn proxy_node(id: &str, host: &str, port: u16) -> ProxyNode {
        ProxyNode {
            id: id.into(),
            name: id.into(),
            protocol: ProxyProtocol::Socks5,
            host: host.into(),
            port,
            username: None,
            password: None,
            cipher: None,
            tls_skip_verify: false,
            supports_udp: true,
            bind_nic_id: None,
            dns: Vec::new(),
            tags: Vec::new(),
            latency_ms: None,
            healthy: true,
        }
    }

    #[test]
    fn bypass_signature_normalizes_sorts_deduplicates_and_tracks_changes() {
        let a = make_ctx(vec![
            proxy_node("n1", "Proxy.Example", 1080),
            proxy_node("n2", "[2001:DB8::1]", 443),
            proxy_node("n3", "proxy.example", 1080),
        ]);
        let b = make_ctx(vec![
            proxy_node("x2", "2001:db8::1", 443),
            proxy_node("x1", "PROXY.EXAMPLE", 1080),
        ]);
        assert_eq!(
            TunEngine::bypass_signature(&a),
            TunEngine::bypass_signature(&b)
        );
        assert_eq!(
            TunEngine::bypass_signature(&a),
            vec![
                ("2001:db8::1".to_owned(), 443),
                ("proxy.example".to_owned(), 1080),
            ]
        );
        let c = make_ctx(vec![proxy_node("n1", "proxy.example", 1081)]);
        assert_ne!(
            TunEngine::bypass_signature(&a),
            TunEngine::bypass_signature(&c)
        );
    }
}
