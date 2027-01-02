#[cfg(not(target_arch = "wasm32"))]
pub mod chain;
pub mod connections;
#[cfg(not(target_arch = "wasm32"))]
pub mod dns;
pub mod driver_policy;
#[cfg(windows)]
pub mod embedded_drivers;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod failure;
#[cfg(not(target_arch = "wasm32"))]
pub mod forward;
#[cfg(not(target_arch = "wasm32"))]
pub mod ipc;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod kernel_routes;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) mod kill_guard;
#[cfg(not(target_arch = "wasm32"))]
pub mod latency;
#[cfg(not(target_arch = "wasm32"))]
pub mod leftovers;
#[cfg(not(target_arch = "wasm32"))]
pub mod limits;
#[cfg(not(target_arch = "wasm32"))]
pub mod loop_guard;
#[cfg(not(target_arch = "wasm32"))]
pub mod mixed;
pub(crate) mod ndis_engine;
pub use ndis_engine::{install_ndis_driver, ndis_driver_missing, remove_bundled_driver, NdisStage};
#[cfg(all(test, not(target_arch = "wasm32")))]
mod chain_matrix_tests;
pub mod nic;
pub mod os_compat;
pub mod platform;
pub mod process;
#[cfg(not(target_arch = "wasm32"))]
pub mod process_control;
#[cfg(not(target_arch = "wasm32"))]
pub mod redirect;
pub mod registry;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod sniff;
#[cfg(not(target_arch = "wasm32"))]
pub mod strict;
#[cfg(not(target_arch = "wasm32"))]
pub mod system_proxy;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod transparent;
#[cfg(not(target_arch = "wasm32"))]
pub mod tun;
#[cfg(not(target_arch = "wasm32"))]
pub mod udp_chain;
#[cfg(not(target_arch = "wasm32"))]
pub mod udp_probe;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod udp_socket;
#[cfg(unix)]
mod unix_command;
#[cfg(not(target_arch = "wasm32"))]
pub mod upstream;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod vpn;
#[cfg(not(target_arch = "wasm32"))]
pub use vpn::{disconnect_all as disconnect_vpns, hang_up_all as hang_up_vpns};
#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(not(target_arch = "wasm32"))]
pub mod wfp;
pub mod wifi;
#[cfg(not(target_arch = "wasm32"))]
pub mod windivert_engine;
#[cfg(target_arch = "wasm32")]
pub use web::loop_guard::LoopGuard;
#[cfg(target_arch = "wasm32")]
pub use web::{answer_with, dns, loop_guard, Ask};

use anyhow::Result;
use arc_swap::ArcSwap;
use proxyfilter_core::{
    AdvancedProtectionConfig, DnsAndLeakConfig, EngineMode, ImplementationStage, PortAuth,
    PortProtocol, RuleEngine, TelemetryStore,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[cfg(not(target_arch = "wasm32"))]
pub use connections::list_system_connections;
pub use connections::{ConnectionTable, SocketState, SystemConnection, MAX_CONNECTIONS};
#[cfg(not(target_arch = "wasm32"))]
pub use loop_guard::{LoopGuard, OutboundFiveTuple};
#[cfg(not(target_arch = "wasm32"))]
pub use nic::{bind_tcp_interface, bind_udp_interface};
pub use nic::{is_foreign_adapter_id, resolve_interface};
#[cfg(not(target_arch = "wasm32"))]
pub use nic::{list_system_interfaces, try_list_system_interfaces};
#[cfg(not(target_arch = "wasm32"))]
pub use os_compat::{
    assess_engine, can_run_as_root, install_progress, install_script, missing_dependencies,
    probe_host, probe_host_compat, start_install, terminal_command,
};
pub use os_compat::{
    driver_arch_dir, locate_runtime_binary, Dependency, EngineReadiness, HostCompat,
    HostEnvironment, InstallError, InstallProgress, PackageManager, ReadinessLevel,
};
pub use platform::is_process_elevated;
pub use process::{
    build_app_snapshot, capture_app_snapshot, current_process_rss_kb, family_of, known_proxy_cores,
    lookup_tcp_owner, lookup_tcp_peer, lookup_udp_owner, AppPortEntry, AppProcessSnapshot,
    FamilyMember, FamilyRole, ProcessNode, RunningProcessInfo,
};
#[cfg(not(target_arch = "wasm32"))]
pub use process::{list_process_nodes, list_running_processes, lookup_process};
pub use registry::EngineDescriptor;
#[cfg(not(target_arch = "wasm32"))]
pub use registry::EngineRegistry;
#[cfg(not(target_arch = "wasm32"))]
pub use system_proxy::{
    SystemProxyManager, SystemProxyRecovery, SystemProxySnapshot, SystemProxyStatus,
    SystemProxyTarget,
};
#[cfg(not(target_arch = "wasm32"))]
pub use upstream::basic_token;
#[cfg(target_arch = "wasm32")]
pub use web::list_system_connections;
#[cfg(target_arch = "wasm32")]
pub use web::EngineRegistry;
#[cfg(target_arch = "wasm32")]
pub use web::{
    answer_async_with, assess_engine, can_run_as_root, install_progress, install_script,
    list_process_nodes_async, list_running_processes_async, list_system_connections_async,
    missing_dependencies, probe_host, seed_host_compat, start_install, terminal_command,
    try_list_system_interfaces_async, AskAsync,
};
#[cfg(target_arch = "wasm32")]
pub use web::{list_process_nodes, list_running_processes, lookup_process};
#[cfg(target_arch = "wasm32")]
pub use web::{list_system_interfaces, try_list_system_interfaces};

/// A fixed word such as a backend's name. Named so that serde does not try to
/// borrow it from the answer the web console's page reads it from.
pub type Word = &'static str;

/// The words come from a fixed set, so keeping each one read back is bounded.
pub(crate) fn leaked<'de, D: serde::Deserializer<'de>>(source: D) -> Result<Word, D::Error> {
    use parking_lot::Mutex;
    use std::collections::BTreeSet;
    use std::sync::OnceLock;
    static WORDS: OnceLock<Mutex<BTreeSet<&'static str>>> = OnceLock::new();
    let text = <String as Deserialize>::deserialize(source)?;
    let mut set = WORDS.get_or_init(Default::default).lock();
    if let Some(&known) = set.get(text.as_str()) {
        return Ok(known);
    }
    if set.len() >= 256 {
        return Ok("");
    }
    let known: &'static str = Box::leak(text.into_boxed_str());
    set.insert(known);
    Ok(known)
}

/// Capabilities of this build for each registered routing engine.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineCapabilities {
    pub tcp: bool,
    pub udp: bool,
    pub process_attribution: bool,
    pub requires_admin: bool,
    pub requires_driver: bool,
}

/// Outcome of a real UDP forwarding & NAT mapping check through a proxy node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UdpProbeOutcome {
    /// Bidirectional UDP relay succeeded; `full_cone` compares the mapped
    /// external address across two independent STUN targets when available.
    Supported {
        latency_ms: u32,
        full_cone: Option<bool>,
    },
    /// Node protocol or `supports_udp` flag does not enable UDP relaying.
    Unsupported,
    /// Upstream refused `UDP ASSOCIATE` or returned an invalid relay endpoint.
    RelayRefused,
    /// Control handshake succeeded (or SS sent datagrams), but no UDP reply arrived.
    Timeout,
    /// Resolution, TCP control connect, local bind, or loop guard failed.
    Failed,
}

#[cfg(not(target_arch = "wasm32"))]
pub use udp_probe::probe_node_udp;

/// Runtime state. `StubReady` is a placeholder and never a running data plane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EngineStatus {
    Stopped,
    Running,
    StubReady,
    Degraded,
}

#[cfg(not(target_arch = "wasm32"))]
/// Shared policy and services used by an engine instance.
#[derive(Clone)]
pub struct EngineContext {
    pub rules: Arc<RuleEngine>,
    pub telemetry: Arc<TelemetryStore>,
    pub loop_guard: Arc<LoopGuard>,
    pub dns_cfg: Arc<ArcSwap<DnsAndLeakConfig>>,
    pub protection: Arc<ArcSwap<AdvancedProtectionConfig>>,
    pub mixed_listen_addr: String,
    pub tun_name: String,
    pub tun_mtu: u16,
    pub tun_ipv6: bool,
    /// Independent Mixed port access, route and meter. Other engines leave it unset.
    pub port: Option<Arc<mixed::PortBinding>>,
    /// How this engine is stacked with others.
    pub stack: StackOptions,
}

#[cfg(not(target_arch = "wasm32"))]
/// What differs when an engine is started next to another one.
#[derive(Debug, Clone, Default)]
pub struct StackOptions {
    /// Password of the main Mixed listener; independent ports carry their own.
    pub mixed_auth: Option<Arc<PortAuth>>,
    /// Client protocols of the main Mixed listener; likewise per independent port.
    pub mixed_protocol: PortProtocol,
    /// Runs beside another engine, which owns DNS and the default action.
    pub companion: bool,
    /// Ports the main listener may take instead while another program holds
    /// the configured one.
    pub fallback_ports: Vec<u16>,
}

#[cfg(not(target_arch = "wasm32"))]
/// Lifecycle contract for pluggable engines and non-routable placeholders.
pub trait TrafficEngine: Send + Sync {
    fn mode(&self) -> EngineMode;
    fn name(&self) -> &'static str;
    fn stage(&self) -> ImplementationStage;
    fn capabilities(&self) -> EngineCapabilities;
    fn status(&self) -> EngineStatus;
    /// Why a degraded engine gave up, when it knows.
    fn fault(&self) -> Option<proxyfilter_core::issue::Issue> {
        None
    }
    /// Where a running engine that opens a listener really bound it.
    fn listen_address(&self) -> Option<std::net::SocketAddr> {
        None
    }
    /// Reserve resources without accepting traffic. `stop()` also releases a reservation.
    /// Engines without resources to reserve can retain the default no-op.
    fn prepare(&self, _ctx: Arc<EngineContext>) -> Result<()> {
        Ok(())
    }
    fn start(&self, ctx: Arc<EngineContext>) -> Result<()>;
    fn stop(&self) -> Result<()>;
    /// Atomically publish a complete policy to new connections on the same listener.
    /// Engines must opt in explicitly; a partial context update is not equivalent.
    fn replace_context(&self, _ctx: Arc<EngineContext>) -> Result<()> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "当前引擎不支持在线替换运行配置",
        )
        .into())
    }
    /// Whether this engine can keep its listener when changing to `mode`.
    /// A compatible mode still requires matching listener settings.
    fn can_switch_in_place(&self, mode: EngineMode) -> bool {
        self.mode() == mode
    }
    /// Publish the mode and policy together, or leave the current listener unchanged.
    /// Only engines explicitly supporting multiple modes may cross this boundary.
    fn replace_mode_context(&self, mode: EngineMode, ctx: Arc<EngineContext>) -> Result<()> {
        anyhow::ensure!(self.mode() == mode, "当前引擎不支持在线切换到 {mode:?}");
        self.replace_context(ctx)
    }
    fn on_rules_reloaded(&self, _rule_version: u64) -> Result<()> {
        Ok(())
    }
}

/// Give the sockets a relay listener accepts send and receive windows wide
/// enough for high-throughput local transfers. Windows grows a window only as
/// far as the measured bandwidth-delay product suggests, which between two
/// programs on one machine stays near 64 KiB and holds the sender back.
/// Accepted sockets inherit the listener's buffers. Elsewhere the system's own
/// tuning is left alone: setting a size would switch it off.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn widen_relay_window(listener: &std::net::TcpListener) {
    #[cfg(windows)]
    {
        let sock_ref = socket2::SockRef::from(listener);
        let _ = sock_ref.set_recv_buffer_size(RELAY_BUF_SIZE);
        let _ = sock_ref.set_send_buffer_size(RELAY_BUF_SIZE);
    }
    #[cfg(not(windows))]
    let _ = listener;
}

/// Widen Windows outbound TCP buffers when dialing loopback or LAN targets
/// (such as local proxy cores or LAN speedtest/intranet servers), where
/// Windows TCP auto-tuning otherwise stalls near 64 KiB. Public WAN targets
/// stay on OS TCP Auto-Tuning and Dynamic Send Buffering so high-BDP links
/// can still scale above 2 MiB.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn widen_outbound_window(socket: &tokio::net::TcpSocket, target: std::net::SocketAddr) {
    #[cfg(windows)]
    {
        if crate::udp_socket::is_non_global_unicast(target.ip()) {
            let sock_ref = socket2::SockRef::from(socket);
            let _ = sock_ref.set_recv_buffer_size(RELAY_BUF_SIZE);
            let _ = sock_ref.set_send_buffer_size(RELAY_BUF_SIZE);
        }
    }
    #[cfg(not(windows))]
    let _ = (socket, target);
}

#[cfg(windows)]
const RELAY_BUF_SIZE: usize = 2 * 1024 * 1024;

#[cfg(all(test, windows))]
mod relay_window_tests {
    #[test]
    fn accepted_relay_sockets_inherit_the_wide_receive_window() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        super::widen_relay_window(&listener);
        let _client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (accepted, _) = listener.accept().unwrap();
        let sock_ref = socket2::SockRef::from(&accepted);
        let recv_size = sock_ref.recv_buffer_size().unwrap();
        let send_size = sock_ref.send_buffer_size().unwrap();
        assert!(recv_size >= super::RELAY_BUF_SIZE, "recv={recv_size}");
        assert!(send_size >= super::RELAY_BUF_SIZE, "send={send_size}");
    }

    #[test]
    fn outbound_window_widens_local_and_lan_sockets_only() {
        for addr in ["127.0.0.1:10808", "192.168.10.10:8080"] {
            let target: std::net::SocketAddr = addr.parse().unwrap();
            let sock = tokio::net::TcpSocket::new_v4().unwrap();
            super::widen_outbound_window(&sock, target);
            let sock_ref = socket2::SockRef::from(&sock);
            assert!(
                sock_ref.recv_buffer_size().unwrap() >= super::RELAY_BUF_SIZE,
                "{addr} recv"
            );
            assert!(
                sock_ref.send_buffer_size().unwrap() >= super::RELAY_BUF_SIZE,
                "{addr} send"
            );
        }

        let wan_target: std::net::SocketAddr = "1.1.1.1:443".parse().unwrap();
        let wan_sock = tokio::net::TcpSocket::new_v4().unwrap();
        let wan_ref = socket2::SockRef::from(&wan_sock);
        let default_recv = wan_ref.recv_buffer_size().unwrap();
        let default_send = wan_ref.send_buffer_size().unwrap();
        super::widen_outbound_window(&wan_sock, wan_target);
        assert_eq!(wan_ref.recv_buffer_size().unwrap(), default_recv);
        assert_eq!(wan_ref.send_buffer_size().unwrap(), default_send);
    }
}
