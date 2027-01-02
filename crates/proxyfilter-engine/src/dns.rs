//! Built-in DNS resolver with FakeIP. It answers only clients that are pointed
//! at it (the TUN engine's captured port-53 traffic, or the optional loopback
//! listener). This module never edits the host's DNS settings; pointing
//! Windows at it is the TUN engine's opt-in (`tun::system_dns`).

mod node;
mod pool;
mod server;
mod service;
mod transport;
pub mod wire;

pub use node::{resolve_node, resolve_through};

pub use pool::{FakePool, PoolStats};
#[cfg(windows)]
pub(crate) use server::serve_stream;
pub(crate) use server::{serve_bridge, serve_datagrams};
pub use service::{DnsService, DnsStats, FakeLookup};
pub(crate) use transport::over_stream;

use crate::tun::device::OutboundGuard;
use anyhow::{Context, Result};
use arc_swap::ArcSwapOption;
use parking_lot::RwLock;
use proxyfilter_core::{CompiledRuleSnapshot, DnsServerConfig, FlowQuery};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

/// Engines read the running resolver here so the packet paths do not need a
/// new field on every `EngineContext` literal.
static CURRENT: ArcSwapOption<DnsService> = ArcSwapOption::const_empty();

/// The global DNS for the engines' own lookups, when the user turned it on.
static GLOBAL: ArcSwapOption<DnsService> = ArcSwapOption::const_empty();
/// Keeps resolver sockets out of the running capture engine's own capture.
/// Paired with a monotonic generation so an older engine stopping late cannot
/// wipe the guard installed by a newer engine.
static OUTBOUND: RwLock<(u64, OutboundGuard)> = RwLock::new((0, OutboundGuard::None));

pub(crate) fn outbound_guard() -> OutboundGuard {
    OUTBOUND.read().1
}

/// Set for as long as a capture engine runs.
pub(crate) struct OutboundScope {
    owner: u64,
}

impl OutboundScope {
    pub(crate) fn enter(guard: OutboundGuard) -> Self {
        let mut current = OUTBOUND.write();
        let owner = current.0.wrapping_add(1).max(1);
        *current = (owner, guard);
        Self { owner }
    }
}

impl Drop for OutboundScope {
    fn drop(&mut self) {
        let mut current = OUTBOUND.write();
        if current.0 == self.owner {
            current.1 = OutboundGuard::None;
        }
    }
}

/// Apply the global DNS to the engines' own lookups. Takes effect at once;
/// off returns them to the system resolver. An unusable setting also leaves
/// the system resolver, which a validated profile cannot reach.
pub fn set_global(cfg: &DnsServerConfig) {
    let service = cfg.app_lookups.then(|| {
        let mut cfg = cfg.clone();
        cfg.enabled = false;
        cfg.mode = proxyfilter_core::DnsServerMode::Normal;
        DnsService::new(&cfg, false, OutboundGuard::None)
            .map(|service| Arc::new(service.following_guard()))
    });
    GLOBAL.store(service.and_then(Result::ok));
    proxyfilter_core::rulesets::resolved::forget_all();
}

/// How long a connection or a DNS question waits for the address a rule needs.
const ADDRESS_WAIT: Duration = Duration::from_secs(2);

/// System lookups running at once. One that timed out keeps its blocking thread
/// until the system gives up, so the permit stays with the thread.
static SYSTEM_LOOKUPS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(32);

/// Look `name` up for the `geoip:` rules when they could change what happens
/// to `query`. Call before matching a connection that only carries a name.
pub(crate) async fn learn_for(rules: &CompiledRuleSnapshot, query: &FlowQuery<'_>) {
    let Some(name) = query.dst_domain.filter(|_| rules.wants_address(query)) else {
        return;
    };
    // The resolvers set in the app, or the system's when neither is on, as for
    // a direct connection by name.
    match current().or_else(|| GLOBAL.load_full()) {
        Some(service) => learn_address(&service, name).await,
        None => {
            // Queue rather than skip: a page load asks for many names at once.
            // A name that never got its turn was not looked up, so nothing is
            // remembered about it.
            let turn = tokio::time::timeout(ADDRESS_WAIT, SYSTEM_LOOKUPS.acquire()).await;
            if let Ok(Ok(permit)) = turn {
                keep(name, system_addresses(name.to_owned(), permit)).await;
            }
        }
    }
}

async fn system_addresses(
    name: String,
    permit: tokio::sync::SemaphorePermit<'static>,
) -> Vec<IpAddr> {
    let found = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        std::net::ToSocketAddrs::to_socket_addrs(&(name.as_str(), 0))
            .map(|all| all.map(|at| at.ip()).filter(node::usable).collect())
            .unwrap_or_default()
    });
    found.await.unwrap_or_default()
}

/// Ask `service` for `name` and keep the answer, or that there was none.
async fn learn_address(service: &DnsService, name: &str) {
    let lookup = async { service.resolve_real(name).await.unwrap_or_default() };
    keep(name, lookup).await;
}

/// Wait for `lookup` a short while and remember what it found for `name`.
async fn keep(name: &str, lookup: impl std::future::Future<Output = Vec<IpAddr>>) {
    // Local names and literal addresses are left alone.
    if name.parse::<IpAddr>().is_ok() || !service::public_name(name) {
        return;
    }
    let addresses = tokio::time::timeout(ADDRESS_WAIT, lookup)
        .await
        .unwrap_or_default();
    proxyfilter_core::rulesets::resolved::remember(name, &addresses);
}

/// The running resolver, if the active engine started one.
pub fn current() -> Option<Arc<DnsService>> {
    CURRENT.load_full()
}

/// Restore the original domain for a flow destination, with the resolver
/// passed explicitly so unit tests do not share global state.
pub fn restore(service: Option<&DnsService>, ip: IpAddr) -> FakeLookup {
    service.map_or(FakeLookup::NotFake, |s| s.classify(ip))
}

/// Addresses for a direct connection to `host`. A literal IP is returned as is;
/// a name goes to the built-in resolver when it runs, then the global DNS when
/// it is on, otherwise to the system.
pub async fn resolve_direct(host: &str, port: u16) -> std::io::Result<Vec<SocketAddr>> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(vec![SocketAddr::new(ip, port)]);
    }
    // Local names are the system's (hosts file, mDNS, the router).
    if service::public_name(host) {
        if let Some(service) = current().or_else(|| GLOBAL.load_full()) {
            if let Ok(ips) = service.resolve_real(host).await {
                return Ok(ips
                    .into_iter()
                    .map(|ip| SocketAddr::new(ip, port))
                    .collect());
            }
            return Err(std::io::Error::other("built-in DNS could not resolve host"));
        }
    }
    Ok(tokio::net::lookup_host((host, port)).await?.collect())
}

/// Owns the resolver, its private runtime and (optionally) loopback listeners.
/// Dropping it unpublishes the resolver and stops the listeners.
pub struct DnsRuntime {
    service: Arc<DnsService>,
    runtime: Option<tokio::runtime::Runtime>,
    listen: Option<SocketAddr>,
    published: bool,
}

impl DnsRuntime {
    /// Start and publish the resolver. `listen` must be a loopback address.
    pub fn start(
        cfg: &DnsServerConfig,
        ipv6: bool,
        guard: OutboundGuard,
        listen: Option<SocketAddr>,
    ) -> Result<Self> {
        let mut runtime =
            Self::start_unpublished(cfg, ipv6, guard, listen, Duration::from_secs(4))?;
        CURRENT.store(Some(Arc::clone(&runtime.service)));
        runtime.published = true;
        proxyfilter_core::rulesets::resolved::forget_all();
        Ok(runtime)
    }

    pub fn start_unpublished(
        cfg: &DnsServerConfig,
        ipv6: bool,
        guard: OutboundGuard,
        listen: Option<SocketAddr>,
        upstream_timeout: Duration,
    ) -> Result<Self> {
        let service = Arc::new(DnsService::new(cfg, ipv6, guard)?.with_timeout(upstream_timeout));
        if let Some(addr) = listen {
            anyhow::ensure!(
                addr.ip().to_canonical().is_loopback(),
                "内置 DNS 只允许监听回环地址"
            );
        }
        let sockets = listen.map(server::bind_pair).transpose()?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("builtin-dns")
            .enable_all()
            .build()
            .context("内置 DNS 运行时初始化失败")?;
        let mut bound = None;
        if let Some((udp, tcp)) = sockets {
            bound = Some(udp.local_addr()?);
            let _entered = runtime.enter();
            let udp = tokio::net::UdpSocket::from_std(udp)?;
            let tcp = tokio::net::TcpListener::from_std(tcp)?;
            runtime.spawn(server::serve_udp(Arc::new(udp), Arc::clone(&service)));
            runtime.spawn(server::serve_tcp(tcp, Arc::clone(&service)));
        }
        Ok(Self {
            service,
            runtime: Some(runtime),
            listen: bound,
            published: false,
        })
    }

    pub fn service(&self) -> &Arc<DnsService> {
        &self.service
    }

    /// The bound loopback address, when a listener was requested.
    pub fn listen_addr(&self) -> Option<SocketAddr> {
        self.listen
    }
}

impl Drop for DnsRuntime {
    fn drop(&mut self) {
        if self.published {
            let mine = Arc::clone(&self.service);
            CURRENT.rcu(|cur| match cur {
                Some(current) if Arc::ptr_eq(current, &mine) => None,
                other => other.clone(),
            });
        }
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outbound_scope_drop_does_not_clear_a_newer_scope() {
        let g1 = OutboundGuard::FwMark(1);
        let g2 = OutboundGuard::FwMark(2);
        let s1 = OutboundScope::enter(g1);
        assert_eq!(outbound_guard(), g1);
        let s2 = OutboundScope::enter(g2);
        assert_eq!(outbound_guard(), g2);
        drop(s1);
        assert_eq!(outbound_guard(), g2);
        drop(s2);
        assert_eq!(outbound_guard(), OutboundGuard::None);
    }

    /// With neither the built-in nor the global DNS on, the system is asked.
    #[tokio::test]
    async fn a_name_is_looked_up_without_any_resolver_of_the_app() {
        use proxyfilter_core::rulesets::{install, resolved, RuleDataFiles};
        use proxyfilter_core::{RoutingRule, RuleAction, TransportProtocol};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("listed.txt");
        std::fs::write(&path, "203.0.113.0/24\n").unwrap();
        let mut files = RuleDataFiles::default();
        files.lists = vec![("listed".into(), path)];
        install(files);
        let rule = RoutingRule {
            id: "listed".into(),
            enabled: true,
            domains: vec!["list:listed".into()],
            action: RuleAction::Block,
            ..Default::default()
        };
        let rules = CompiledRuleSnapshot::compile(1, vec![rule], Vec::new(), RuleAction::Direct);
        // `.invalid` never resolves, so only the attempt shows.
        for name in ["asked.invalid", "printer.local"] {
            learn_for(
                &rules,
                &FlowQuery {
                    process_name: "curl",
                    process_path: "",
                    dst_domain: Some(name),
                    dst_ip: None,
                    dst_port: 443,
                    protocol: TransportProtocol::Tcp,
                },
            )
            .await;
        }
        assert!(resolved::settled("asked.invalid"));
        assert!(!resolved::settled("printer.local"));
        install(RuleDataFiles::default());
    }
}
