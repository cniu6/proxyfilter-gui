//! Resolve only the selected network hop. Never retry a failed route as Direct.

use super::{http, socks, Blocked, Endpoint};
use crate::{chain, nic::bind_tcp_interface_or_fallback, LoopGuard, OutboundFiveTuple};
use anyhow::{bail, Context, Result};
use proxyfilter_core::{
    is_multicast_or_link_local, AdvancedProtectionConfig, CompiledRuleSnapshot, DnsAndLeakConfig,
    FlowQuery, Ipv6LeakPolicy, NicMissingPolicy, ProxyProtocol, RuleAction, TransportProtocol,
    UpstreamRoute,
};
use std::net::{IpAddr, SocketAddr};
use tokio::io::BufReader;
use tokio::net::{TcpSocket, TcpStream};

pub(super) struct Dial<'a> {
    pub target: &'a Endpoint,
    pub query: &'a FlowQuery<'a>,
    pub action: &'a RuleAction,
    pub via_nic: Option<&'a str>,
    pub nic_missing_policy: NicMissingPolicy,
    pub rules: &'a CompiledRuleSnapshot,
    pub port: Option<&'a super::PortBinding>,
    pub listener: SocketAddr,
    pub guard: &'a LoopGuard,
    pub protection: &'a AdvancedProtectionConfig,
    pub dns: &'a DnsAndLeakConfig,
}

impl Dial<'_> {
    pub(super) async fn connect(
        &self,
        route: Option<&UpstreamRoute>,
    ) -> Result<BufReader<TcpStream>> {
        let target = self.target;
        Blocked::check(self.guard.check_connection_loop(
            &target.host,
            target.port,
            &self.listener.to_string(),
            &self.protection.loop_detection,
        ))?;
        let target_ip = target.host.parse::<IpAddr>().ok();
        if self.dns.bypass_lan_multicast && target_ip.is_some_and(is_multicast_or_link_local) {
            return Err(Blocked("not a unicast destination").into());
        }
        match self.action {
            RuleAction::Block => Err(Blocked("blocked by rule").into()),
            RuleAction::Direct => self.dial(target, None, false).await,
            RuleAction::DirectNic(id) => self.dial(target, Some(id), false).await,
            RuleAction::AdaptiveGroup { .. } => bail!("unresolved adaptive group"),
            RuleAction::Proxy(_) => {
                let route = route.context("missing proxy node")?;
                chain::check_route(route)?;
                // Every hop is checked against the listener and the destination,
                // not only the entry this socket dials.
                for later in route.onward() {
                    self.check_proxy(chain::bare_host(&later.host), later.port)?;
                }
                let entry = route.entry();
                let hop = Endpoint::new(chain::bare_host(&entry.host), entry.port)?;
                self.check_proxy(&hop.host, hop.port)?;
                let mut stream = self
                    .dial(&hop, self.via_nic.or(entry.bind_nic_id.as_deref()), true)
                    .await?;
                // Raw socket reads: front hops must not buffer the exit's bytes.
                chain::reach_exit(stream.get_mut(), route).await?;
                let proxy = &route.exit;
                match proxy.protocol {
                    ProxyProtocol::Http => http::upstream(&mut stream, target).await?,
                    ProxyProtocol::Socks5 => {
                        socks::upstream(stream.get_mut(), 1, &target.host, target.port).await?;
                    }
                    _ => bail!("unsupported upstream protocol"),
                }
                self.guard
                    .record_server(proxy, stream.get_ref().peer_addr()?.ip());
                Ok(stream)
            }
        }
    }

    fn check_proxy(&self, host: &str, port: u16) -> Result<()> {
        Blocked::check(self.guard.check_listener_loop(host, port, self.listener))?;
        Blocked::check(self.guard.check_upstream_loop(
            &self.target.host,
            self.target.port,
            host,
            port,
        ))
    }

    async fn dial(
        &self,
        hop: &Endpoint,
        nic: Option<&str>,
        proxy: bool,
    ) -> Result<BufReader<TcpStream>> {
        let resolved = crate::dns::resolve_direct(&hop.host, hop.port).await?;
        let mut last_error: Option<anyhow::Error> = None;
        let mut policy_denied = false;
        for address in resolved.into_iter().take(16) {
            let ip = address.ip().to_canonical();
            if proxy {
                self.check_proxy(&ip.to_string(), address.port())?;
                if ip.is_ipv4()
                    && self.target.host.parse::<std::net::Ipv6Addr>().is_ok()
                    && self.protection.dns_ip_leak_protection
                    && self.dns.ipv6_policy == Ipv6LeakPolicy::BlockIpv6WhenProxyIsV4
                {
                    policy_denied = true;
                    continue;
                }
            } else {
                Blocked::check(self.guard.check_listener_loop(
                    &ip.to_string(),
                    address.port(),
                    self.listener,
                ))?;
                if self.query.dst_ip.is_none() {
                    Blocked::check(self.guard.check_resolved_burst(
                        ip,
                        address.port(),
                        &self.protection.loop_detection,
                    ))?;
                }
                // A domain-only decision cannot pre-authorize every DNS answer.
                // Keep domain and app metadata; preview never increments rule hits.
                if self.query.dst_ip.is_none() {
                    let candidate = FlowQuery {
                        dst_ip: Some(ip),
                        ..self.query.clone()
                    };
                    if super::port::evaluate(self.port, self.rules, &candidate, false).action
                        != *self.action
                    {
                        policy_denied = true;
                        continue;
                    }
                }
            }
            if ip.is_unspecified()
                || (self.dns.bypass_lan_multicast && is_multicast_or_link_local(ip))
            {
                return Err(Blocked("not a unicast hop").into());
            }
            let socket = if address.is_ipv4() {
                TcpSocket::new_v4()?
            } else {
                TcpSocket::new_v6()?
            };
            let bound = if let Some(id) = nic {
                match bind_tcp_interface_or_fallback(&socket, address, id, self.nic_missing_policy)
                    .await
                {
                    Ok(bound) => bound,
                    Err(err) if err.is::<crate::nic::NicFamilyMismatch>() => {
                        last_error = Some(err);
                        continue;
                    }
                    Err(err) => return Err(err),
                }
            } else {
                false
            };
            self.guard.socket_guard(bound).protect(&socket, address)?;
            match socket.connect(address).await {
                Ok(stream) => {
                    self.guard.register_outbound_socket(OutboundFiveTuple {
                        proto: TransportProtocol::Tcp,
                        local: stream.local_addr()?,
                        remote: stream.peer_addr()?,
                    });
                    return Ok(BufReader::new(stream));
                }
                Err(error) => last_error = Some(error.into()),
            }
        }
        if policy_denied && last_error.is_none() {
            return Err(Blocked("resolved addresses incompatible with selected route").into());
        }
        Err(last_error.context("no addresses for selected hop")?)
    }
}
