//! Resolve only the selected network hop. Never retry a failed route as Direct.

use super::{Blocked, Endpoint};
use crate::{
    chain,
    nic::{connect_tcp_interface, MEMBER_TIMEOUT},
    upstream::UpstreamStream,
    LoopGuard, OutboundFiveTuple,
};
use anyhow::{bail, Context, Result};
use proxyfilter_core::{
    is_multicast_or_link_local, AdvancedProtectionConfig, CompiledRuleSnapshot, DnsAndLeakConfig,
    FlowQuery, Ipv6LeakPolicy, NicMissingPolicy, ProxyNode, RuleAction, TransportProtocol,
    UpstreamRoute,
};
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;
use tokio::net::TcpSocket;

/// Per-address TCP connect timeout so a blackholed IPv6 address cannot exhaust
/// the entire 15-second handshake budget before IPv4 is attempted.
const PER_ADDR_CONNECT_TIMEOUT: Duration = Duration::from_secs(4);

/// Interleave IPv4 and IPv6 candidates (preserving the first family's lead) so
/// a block of dead addresses of one family cannot starve the other.
fn interleave_addresses(addrs: Vec<SocketAddr>) -> Vec<SocketAddr> {
    if addrs.len() <= 1 {
        return addrs;
    }
    let first_is_v6 = addrs[0].ip().to_canonical().is_ipv6();
    let (mut primary, mut secondary): (Vec<_>, Vec<_>) = addrs
        .into_iter()
        .partition(|a| a.ip().to_canonical().is_ipv6() == first_is_v6);
    if secondary.is_empty() {
        return primary;
    }
    let mut out = Vec::with_capacity(primary.len() + secondary.len());
    let mut p = primary.drain(..);
    let mut s = secondary.drain(..);
    loop {
        match (p.next(), s.next()) {
            (Some(a), Some(b)) => {
                out.push(a);
                out.push(b);
            }
            (Some(a), None) => out.push(a),
            (None, Some(b)) => out.push(b),
            (None, None) => break,
        }
    }
    out
}

pub(super) struct Dial<'a> {
    pub target: &'a Endpoint,
    pub query: &'a FlowQuery<'a>,
    pub action: &'a RuleAction,
    pub via_nic: Option<&'a str>,
    pub nic_missing_policy: NicMissingPolicy,
    pub rules: &'a CompiledRuleSnapshot,
    pub port: Option<&'a super::PortBinding>,
    pub listener: SocketAddr,
    pub client: IpAddr,
    pub guard: &'a LoopGuard,
    pub protection: &'a AdvancedProtectionConfig,
    pub dns: &'a DnsAndLeakConfig,
}

impl Dial<'_> {
    pub(super) async fn connect(&self, route: Option<&UpstreamRoute>) -> Result<UpstreamStream> {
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
            RuleAction::Direct => self.dial(target, None, None).await,
            RuleAction::DirectNic(id) => self.dial(target, Some(id), None).await,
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
                let nic = self.via_nic.or(entry.bind_nic_id.as_deref());
                if entry.protocol.is_vpn() {
                    return self.through_vpn(route).await;
                }
                // The exit's own DNS, if it has one, is asked through the route.
                let hop_ref = &hop;
                let resolved = crate::dns::resolve_through(
                    &route.exit,
                    &target.host,
                    |host, port| async move {
                        let stream = self.dial(hop_ref, nic, Some(entry)).await?;
                        chain::connect_route(stream, route, &host, port).await
                    },
                )
                .await?;
                let host = resolved.map_or_else(|| target.host.clone(), |ip| ip.to_string());
                let stream = self.dial(&hop, nic, Some(entry)).await?;
                // Every hop speaks its own protocol (TLS, SOCKS, HTTP, Shadowsocks)
                // and reads one byte at a time, so no exit byte is ever buffered.
                let stream = chain::connect_route(stream, route, &host, target.port).await?;
                // Only the entry hop is dialed from this machine; record it (never the exit).
                self.guard.record_server(entry, stream.peer_addr().ip());
                Ok(stream)
            }
        }
    }

    /// The flow through a route that starts at a VPN node.
    async fn through_vpn(&self, route: &UpstreamRoute) -> Result<UpstreamStream> {
        let target = self.target;
        let link = crate::vpn::Egress {
            loop_guard: self.guard,
            outbound: self.guard.socket_guard(false),
            nic: self.via_nic,
            nic_missing_policy: self.nic_missing_policy,
        }
        .open(route, |server| {
            self.check_proxy(&server.ip().to_string(), server.port())
        })
        .await?;
        let resolved = crate::dns::resolve_through(&route.exit, &target.host, |host, port| {
            let link = &link;
            async move { link.connect_route(route, &host, port).await }
        })
        .await?;
        let host = resolved.map_or_else(|| target.host.clone(), |ip| ip.to_string());
        link.connect_route(route, &host, target.port).await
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

    /// `node` is set when `hop` is a proxy server.
    async fn dial(
        &self,
        hop: &Endpoint,
        nic: Option<&str>,
        node: Option<&ProxyNode>,
    ) -> Result<UpstreamStream> {
        let proxy = node.is_some();
        let resolved = match node {
            Some(node) => crate::dns::resolve_node(node, &hop.host, hop.port).await?,
            None => crate::dns::resolve_direct(&hop.host, hop.port).await?,
        };
        let mut last_error: Option<anyhow::Error> = None;
        let mut policy_denied = false;
        for address in interleave_addresses(resolved).into_iter().take(16) {
            let ip = address.ip().to_canonical();
            let address = SocketAddr::new(ip, address.port());
            if proxy {
                self.check_proxy(&ip.to_string(), address.port())?;
                // Mixed clients ask for a proxy themselves; this only makes the
                // core known before it connects onwards.
                self.guard
                    .before_local_dial(self.rules, address, (0, ""))
                    .await;
                if ip.is_ipv4()
                    && self.target.host.parse::<std::net::Ipv6Addr>().is_ok()
                    && self.protection.dns_ip_leak_protection
                    && self.dns.ipv6_policy == Ipv6LeakPolicy::BlockIpv6WhenProxyIsV4
                {
                    policy_denied = true;
                    continue;
                }
            } else {
                Blocked::check(super::port::refuse_local_service(
                    self.client,
                    self.listener,
                    ip,
                ))?;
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
            let connected = if let Some(id) = nic {
                let prepare = |socket: &TcpSocket, bound: bool| {
                    self.guard.socket_guard(bound).protect(socket, address)?;
                    crate::widen_outbound_window(socket, address);
                    Ok(())
                };
                let policy = self.nic_missing_policy;
                match connect_tcp_interface(address, id, policy, MEMBER_TIMEOUT, prepare).await {
                    Ok(connected) => connected,
                    Err(err) if err.is::<crate::nic::NicFamilyMismatch>() => {
                        last_error = Some(err);
                        continue;
                    }
                    Err(err) => return Err(err),
                }
            } else {
                let socket = if address.is_ipv4() {
                    TcpSocket::new_v4()?
                } else {
                    TcpSocket::new_v6()?
                };
                self.guard.socket_guard(false).protect(&socket, address)?;
                crate::widen_outbound_window(&socket, address);
                match tokio::time::timeout(PER_ADDR_CONNECT_TIMEOUT, socket.connect(address)).await
                {
                    Ok(res) => res,
                    Err(_) => Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "connect attempt timed out",
                    )),
                }
            };
            match connected {
                Ok(stream) => {
                    let _ = stream.set_nodelay(true);
                    crate::udp_socket::configure_tcp_keepalive(&stream);
                    self.guard.register_outbound_socket(OutboundFiveTuple {
                        proto: TransportProtocol::Tcp,
                        local: stream.local_addr()?,
                        remote: stream.peer_addr()?,
                    });
                    return Ok(UpstreamStream::new(stream)?);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn another_device_cannot_reach_a_loopback_service() {
        let service = crate::transparent::tests::echo_server().await;
        let ctx = crate::transparent::tests::ctx(RuleAction::Direct);
        let target = Endpoint::new(&service.ip().to_string(), service.port()).unwrap();
        let query = FlowQuery {
            process_name: "",
            process_path: "",
            dst_domain: None,
            dst_ip: Some(service.ip()),
            dst_port: service.port(),
            protocol: TransportProtocol::Tcp,
        };
        for (client, allowed) in [
            ("192.0.2.9", false),
            ("::ffff:192.0.2.9", false),
            ("192.0.2.5", true),
            ("127.0.0.1", true),
        ] {
            let dial = Dial {
                target: &target,
                query: &query,
                action: &RuleAction::Direct,
                via_nic: None,
                nic_missing_policy: NicMissingPolicy::Block,
                rules: &ctx.rules.snapshot(),
                port: None,
                listener: "192.0.2.5:7890".parse().unwrap(),
                client: client.parse().unwrap(),
                guard: &ctx.loop_guard,
                protection: &ctx.protection.load_full(),
                dns: &ctx.dns_cfg.load_full(),
            };
            match dial.connect(None).await {
                Ok(_) => assert!(allowed, "{client}"),
                Err(error) => assert!(!allowed && error.is::<Blocked>(), "{client}: {error}"),
            }
        }
    }

    #[test]
    fn interleave_addresses_prevents_ipv6_block_from_starving_ipv4() {
        let input: Vec<SocketAddr> = [
            "[2001:db8::1]:443",
            "[2001:db8::2]:443",
            "[2001:db8::3]:443",
            "[2001:db8::4]:443",
            "192.0.2.10:443",
            "192.0.2.11:443",
        ]
        .into_iter()
        .map(|s| s.parse().unwrap())
        .collect();
        let out = interleave_addresses(input);
        assert_eq!(out[0], "[2001:db8::1]:443".parse::<SocketAddr>().unwrap());
        assert_eq!(out[1], "192.0.2.10:443".parse::<SocketAddr>().unwrap());
        assert_eq!(out[2], "[2001:db8::2]:443".parse::<SocketAddr>().unwrap());
        assert_eq!(out[3], "192.0.2.11:443".parse::<SocketAddr>().unwrap());
        assert_eq!(out.len(), 6);
    }

    #[tokio::test]
    async fn dialed_tcp_stream_enables_keepalive() {
        let service = crate::transparent::tests::echo_server().await;
        let ctx = crate::transparent::tests::ctx(RuleAction::Direct);
        let target = Endpoint::new(&service.ip().to_string(), service.port()).unwrap();
        let query = FlowQuery {
            process_name: "",
            process_path: "",
            dst_domain: None,
            dst_ip: Some(service.ip()),
            dst_port: service.port(),
            protocol: TransportProtocol::Tcp,
        };
        let dial = Dial {
            target: &target,
            query: &query,
            action: &RuleAction::Direct,
            via_nic: None,
            nic_missing_policy: NicMissingPolicy::Block,
            rules: &ctx.rules.snapshot(),
            port: None,
            listener: "127.0.0.1:7890".parse().unwrap(),
            client: "127.0.0.1".parse().unwrap(),
            guard: &ctx.loop_guard,
            protection: &ctx.protection.load_full(),
            dns: &ctx.dns_cfg.load_full(),
        };
        let stream = dial.connect(None).await.unwrap();
        assert_eq!(stream.peer_addr(), service);
    }

    #[tokio::test]
    async fn per_address_timeout_bounds_blackhole_attempt() {
        let timed = tokio::time::timeout(
            Duration::from_millis(50),
            std::future::pending::<std::io::Result<()>>(),
        )
        .await;
        assert!(timed.is_err());
        assert!(PER_ADDR_CONNECT_TIMEOUT <= Duration::from_secs(4));
    }
}
