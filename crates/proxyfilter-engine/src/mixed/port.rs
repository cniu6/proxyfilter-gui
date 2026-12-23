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

    pub(super) fn permits(&self, address: SocketAddr, peer: IpAddr) -> bool {
        self.live.load(Ordering::Acquire)
            && self.address == address
            && if address.ip().is_loopback() {
                peer.is_loopback()
            } else {
                self.clients.iter().any(|network| network.contains(&peer))
            }
    }

    /// Verify that an explicit `listen_nic_id` is still up and owns the bound IP.
    pub fn validate_interface(&self) -> Result<()> {
        let Some(id) = &self.config.listen_nic_id else {
            return Ok(());
        };
        let interfaces = crate::try_list_system_interfaces().context(Issue::PortAdapter)?;
        ensure!(
            interfaces.iter().any(|nic| nic.is_up
                && nic.id == *id
                && nic
                    .ipv4
                    .iter()
                    .chain(&nic.ipv6)
                    .any(|ip| ip.parse::<IpAddr>() == Ok(self.address.ip()))),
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
        Some(port) => port.permits(local, peer),
        None => local.ip().is_loopback() && peer.is_loopback(),
    }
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
}
