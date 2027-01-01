//! Independent ports share routing, protection and the global connection store.
use crate::{EngineContext, LoopGuard};
use anyhow::{ensure, Context, Result};
use ipnet::IpNet;
use proxyfilter_core::{
    issue::Issue, telemetry::PortMeter, CompiledRuleSnapshot, FlowQuery, MatchOutcome, ProxyPort,
};
use std::{
    net::{IpAddr, SocketAddr},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

/// A validated endpoint, an immutable route override, and the counters for one port ID.
pub struct PortBinding {
    pub(super) address: SocketAddr,
    clients: Vec<IpNet>,
    pub(super) config: ProxyPort,
    pub(super) meter: Arc<PortMeter>,
    live: AtomicBool,
    ready: tokio::sync::Notify,
}

impl PortBinding {
    /// Staged workers reject all clients until the settings transaction commits.
    pub fn staged(config: &ProxyPort, meter: Arc<PortMeter>) -> Result<Self> {
        let (address, clients) = config.binding()?;
        Ok(Self {
            address,
            clients,
            config: config.clone(),
            meter,
            live: AtomicBool::new(false),
            ready: Default::default(),
        })
    }

    /// Open admission only after persistence and all requested bindings have succeeded.
    pub fn activate(&self) {
        self.live.store(true, Ordering::Release);
        self.ready.notify_waiters();
    }

    pub(super) async fn wait(&self) {
        loop {
            let notified = self.ready.notified();
            if self.live.load(Ordering::Acquire) {
                return;
            }
            notified.await;
        }
    }

    pub(super) fn is_live(&self) -> bool {
        self.live.load(Ordering::Acquire)
    }

    pub(super) fn permits(&self, address: SocketAddr, peer: IpAddr) -> bool {
        let peer = peer.to_canonical();
        self.live.load(Ordering::Acquire)
            && self.address == address
            && if address.ip().to_canonical().is_loopback() {
                peer.is_loopback()
            } else {
                self.clients.iter().any(|network| {
                    network.contains(&peer)
                        || match (network, peer) {
                            (IpNet::V6(net6), IpAddr::V4(v4)) => {
                                net6.prefix_len() >= 96
                                    && net6.addr().to_ipv4_mapped().is_some()
                                    && net6.contains(&v4.to_ipv6_mapped())
                            }
                            _ => false,
                        }
                })
            }
    }

    /// Verify that an explicit `listen_nic_id` is still up and owns the bound IP.
    pub fn validate_interface(&self) -> Result<()> {
        let Some(id) = &self.config.listen_nic_id else {
            return Ok(());
        };
        let expected_ip = self.address.ip().to_canonical();
        let interfaces = crate::try_list_system_interfaces().context(Issue::PortAdapter)?;
        ensure!(
            interfaces.iter().any(|nic| nic.is_up
                && nic.id == *id
                && nic
                    .ipv4
                    .iter()
                    .chain(&nic.ipv6)
                    .filter_map(|raw| raw.split('/').next()?.trim().parse::<IpAddr>().ok())
                    .any(|ip| ip.to_canonical() == expected_ip)),
            Issue::PortAdapter
        );
        Ok(())
    }
}

pub(super) fn address(ctx: &EngineContext) -> Result<SocketAddr> {
    if let Some(port) = &ctx.port {
        ensure!(
            port.address.to_string() == ctx.mixed_listen_addr,
            Issue::PortBind
        );
        return Ok(port.address);
    }
    super::lifecycle::listen_address(&ctx.mixed_listen_addr)
}

pub(super) fn permits(ctx: &EngineContext, local: SocketAddr, peer: IpAddr) -> bool {
    match &ctx.port {
        Some(port) => {
            let allowed = port.permits(local, peer);
            if !allowed && port.is_live() {
                port.meter.record_rejected();
            }
            allowed
        }
        None => local.ip().to_canonical().is_loopback() && peer.to_canonical().is_loopback(),
    }
}

/// Why `client` may not reach `destination` directly from here, if it may not.
/// A service on a loopback address is meant for this computer alone; a port
/// opened to other devices would hand it to every one of them.
pub(super) fn refuse_local_service(
    client: IpAddr,
    listener: SocketAddr,
    destination: IpAddr,
) -> Option<&'static str> {
    let client = client.to_canonical();
    // A program here that uses the port's own address connects from it.
    let own = client.is_loopback() || client == listener.ip().to_canonical();
    (!own && destination.to_canonical().is_loopback())
        .then_some("a service meant for this computer only")
}

pub(super) fn evaluate(
    port: Option<&PortBinding>,
    rules: &CompiledRuleSnapshot,
    query: &FlowQuery<'_>,
    count: bool,
) -> MatchOutcome {
    match port {
        Some(port) => rules.port_route(&port.config, query, count),
        None if count => rules.evaluate(query),
        None => rules.preview(query),
    }
}

/// Keep registration for the worker's whole lifetime, including pending handshakes.
pub(super) struct Registration(pub(super) Arc<LoopGuard>, pub(super) SocketAddr);
impl Drop for Registration {
    fn drop(&mut self) {
        self.0.unregister_listener(self.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn allowlist_is_exact_and_cannot_enable_a_staged_socket() {
        let addr = "192.0.2.1:9900".parse().unwrap();
        let cfg = ProxyPort {
            listen_addr: "192.0.2.1:9900".into(),
            listen_nic_id: Some("adapter".into()),
            allowed_clients: vec!["192.0.2.8/30".into()],
            ..Default::default()
        };
        let port = PortBinding::staged(&cfg, Arc::default()).unwrap();
        let peer = "192.0.2.9".parse().unwrap();
        assert!(!port.permits(addr, peer));
        port.activate();
        assert!(port.permits(addr, peer));
        assert!(!port.permits(addr, "192.0.2.15".parse().unwrap()));
        assert!(!port.permits(addr, "::1".parse().unwrap()));
        assert!(!port.permits("192.0.2.2:9900".parse().unwrap(), peer));
        assert!(port.validate_interface().is_err());
    }

    #[test]
    fn ipv4_mapped_ipv6_peers_match_canonical_allowlists_without_widening_v6_prefixes() {
        let v4_addr: SocketAddr = "192.0.2.1:9900".parse().unwrap();
        let v4_cfg = ProxyPort {
            listen_addr: "192.0.2.1:9900".into(),
            listen_nic_id: Some("adapter".into()),
            allowed_clients: vec!["192.0.2.8/30".into()],
            ..Default::default()
        };
        let v4_port = PortBinding::staged(&v4_cfg, Arc::default()).unwrap();
        v4_port.activate();
        assert!(v4_port.permits(v4_addr, "::ffff:192.0.2.9".parse().unwrap()));
        assert!(!v4_port.permits(v4_addr, "::ffff:192.0.2.15".parse().unwrap()));

        // Context wrapper records rejections only once the binding is live.
        let staged_meter = Arc::new(PortMeter::default());
        let staged = PortBinding::staged(&v4_cfg, Arc::clone(&staged_meter)).unwrap();
        let mut ctx = EngineContext {
            mixed_listen_addr: "192.0.2.1:9900".into(),
            rules: Arc::new(proxyfilter_core::RuleEngine::new(
                Vec::new(),
                Vec::new(),
                proxyfilter_core::RuleAction::Direct,
            )),
            telemetry: Arc::new(proxyfilter_core::TelemetryStore::new()),
            loop_guard: Arc::new(LoopGuard::default()),
            dns_cfg: Arc::new(arc_swap::ArcSwap::from_pointee(
                proxyfilter_core::DnsAndLeakConfig::default(),
            )),
            protection: Arc::new(arc_swap::ArcSwap::from_pointee(
                proxyfilter_core::AdvancedProtectionConfig::default(),
            )),
            port: Some(Arc::new(staged)),
            tun_name: "test".into(),
            tun_mtu: 1500,
            tun_ipv6: false,
            stack: Default::default(),
        };
        assert!(!permits(&ctx, v4_addr, "192.0.2.15".parse().unwrap()));
        assert_eq!(staged_meter.totals().rejected, 0);
        let live_meter = Arc::new(PortMeter::default());
        let live = PortBinding::staged(&v4_cfg, Arc::clone(&live_meter)).unwrap();
        live.activate();
        ctx.port = Some(Arc::new(live));
        assert!(!permits(&ctx, v4_addr, "192.0.2.15".parse().unwrap()));
        assert_eq!(live_meter.totals().rejected, 1);
        assert!(permits(&ctx, v4_addr, "192.0.2.9".parse().unwrap()));
        assert_eq!(live_meter.totals().rejected, 1);

        let v6_addr: SocketAddr = "[2001:db8::1]:9900".parse().unwrap();
        let v6_only_cfg = ProxyPort {
            listen_addr: "[2001:db8::1]:9900".into(),
            listen_nic_id: Some("adapter".into()),
            allowed_clients: vec!["2001:db8::/48".into()],
            ..Default::default()
        };
        let v6_port = PortBinding::staged(&v6_only_cfg, Arc::default()).unwrap();
        v6_port.activate();
        assert!(v6_port.permits(v6_addr, "2001:db8::2".parse().unwrap()));
        assert!(!v6_port.permits(v6_addr, "192.0.2.9".parse().unwrap()));
        assert!(!v6_port.permits(v6_addr, "::ffff:192.0.2.9".parse().unwrap()));

        // Loopback listener admission must also accept canonical ::ffff:127.0.0.1 peers.
        let loop_cfg = ProxyPort {
            listen_addr: "127.0.0.1:9901".into(),
            ..Default::default()
        };
        let loop_port = PortBinding::staged(&loop_cfg, Arc::default()).unwrap();
        loop_port.activate();
        assert!(loop_port.permits(
            "127.0.0.1:9901".parse().unwrap(),
            "::ffff:127.0.0.1".parse().unwrap()
        ));
    }
}
