//! Built-in DNS resolver with FakeIP. It answers only clients that are pointed
//! at it (the TUN engine's captured port-53 traffic, or the optional loopback
//! listener). It never edits the host's DNS settings.

mod pool;
mod server;
mod service;
pub mod wire;

pub use pool::{FakePool, PoolStats};
pub(crate) use server::{serve_bridge, serve_datagrams};
pub use service::{DnsService, DnsStats, FakeLookup};

use crate::tun::device::OutboundGuard;
use anyhow::{Context, Result};
use arc_swap::ArcSwapOption;
use proxyfilter_core::DnsServerConfig;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

/// Engines read the running resolver here so the packet paths do not need a
/// new field on every `EngineContext` literal.
static CURRENT: ArcSwapOption<DnsService> = ArcSwapOption::const_empty();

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
/// a name goes to the built-in resolver when it runs, otherwise to the system.
pub(crate) async fn resolve_direct(host: &str, port: u16) -> std::io::Result<Vec<SocketAddr>> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(vec![SocketAddr::new(ip, port)]);
    }
    if let Some(service) = current() {
        if let Ok(ips) = service.resolve_real(host).await {
            return Ok(ips
                .into_iter()
                .map(|ip| SocketAddr::new(ip, port))
                .collect());
        }
        return Err(std::io::Error::other("built-in DNS could not resolve host"));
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
            anyhow::ensure!(addr.ip().is_loopback(), "内置 DNS 只允许监听回环地址");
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
