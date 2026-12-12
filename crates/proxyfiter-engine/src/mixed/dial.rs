//! Resolve only the selected network hop. Never retry a failed route as Direct.

use super::{http, socks, Blocked, Endpoint};
use crate::{nic::bind_tcp_interface, LoopGuard, OutboundFiveTuple};
use anyhow::{bail, ensure, Context, Result};
use proxyfiter_core::{
    AdvancedProtectionConfig, DnsAndLeakConfig, FakeIpPool, Ipv6LeakPolicy, ProxyNode,
    ProxyProtocol, RuleAction, TransportProtocol,
};
use std::net::{IpAddr, SocketAddr};
use tokio::io::BufReader;
use tokio::net::{lookup_host, TcpSocket, TcpStream};

pub(super) struct Dial<'a> {
    pub target: &'a Endpoint,
    pub listener: SocketAddr,
    pub guard: &'a LoopGuard,
    pub protection: &'a AdvancedProtectionConfig,
    pub dns: &'a DnsAndLeakConfig,
}

impl Dial<'_> {
    pub(super) async fn connect(
        &self,
        action: &RuleAction,
        node: Option<&ProxyNode>,
    ) -> Result<BufReader<TcpStream>> {
        let target = self.target;
        Blocked::check(self.guard.check_connection_loop(
            &target.host,
            target.port,
            &self.listener.to_string(),
            &self.protection.loop_detection,
        ))?;
        let target_ip = target.host.parse::<IpAddr>().ok();
        if self.dns.bypass_lan_multicast
            && target_ip.is_some_and(FakeIpPool::is_multicast_or_link_local)
        {
            return Err(Blocked("not a unicast destination").into());
        }
        match action {
            RuleAction::Block => Err(Blocked("blocked by rule").into()),
            RuleAction::Direct => self.dial(target, None, false).await,
            RuleAction::DirectNic(id) => self.dial(target, Some(id), false).await,
            RuleAction::AdaptiveGroup { .. } => bail!("unresolved adaptive group"),
            RuleAction::Proxy(_) => {
                let proxy = node.context("missing proxy node")?;
                ensure!(
                    proxy.username.is_none() && proxy.password.is_none(),
                    "authenticated upstream unsupported"
                );
                ensure!(
                    matches!(proxy.protocol, ProxyProtocol::Http | ProxyProtocol::Socks5),
                    "unsupported upstream protocol"
                );
                ensure!(proxy.port != 0, "missing upstream port");
                let host = proxy
                    .host
                    .strip_prefix('[')
                    .and_then(|h| h.strip_suffix(']'))
                    .unwrap_or(&proxy.host);
                let hop = Endpoint::new(host, proxy.port)?;
                self.check_proxy(&hop.host, hop.port)?;
                let mut stream = self.dial(&hop, proxy.bind_nic_id.as_deref(), true).await?;
                match proxy.protocol {
                    ProxyProtocol::Http => http::upstream(&mut stream, target).await?,
                    ProxyProtocol::Socks5 => {
                        socks::upstream(stream.get_mut(), 1, &target.host, target.port).await?;
                    }
                    _ => bail!("unsupported upstream protocol"),
                }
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
        let resolved = lookup_host((hop.host.as_str(), hop.port)).await?;
        let mut last_error = None;
        for address in resolved.take(16) {
            let ip = address.ip().to_canonical();
            if proxy {
                self.check_proxy(&ip.to_string(), address.port())?;
                if ip.is_ipv4()
                    && self.target.host.parse::<std::net::Ipv6Addr>().is_ok()
                    && self.protection.dns_ip_leak_protection
                    && self.dns.ipv6_policy == Ipv6LeakPolicy::BlockIpv6WhenProxyIsV4
                {
                    return Err(Blocked("IPv6 over IPv4 proxy is disabled").into());
                }
            } else {
                Blocked::check(self.guard.check_listener_loop(
                    &ip.to_string(),
                    address.port(),
                    self.listener,
                ))?;
            }
            if ip.is_unspecified()
                || (self.dns.bypass_lan_multicast && FakeIpPool::is_multicast_or_link_local(ip))
            {
                return Err(Blocked("not a unicast hop").into());
            }
            let socket = if address.is_ipv4() {
                TcpSocket::new_v4()?
            } else {
                TcpSocket::new_v6()?
            };
            if let Some(id) = nic {
                bind_tcp_interface(&socket, address, id).await?;
            }
            match socket.connect(address).await {
                Ok(stream) => {
                    self.guard.register_outbound_socket(OutboundFiveTuple {
                        proto: TransportProtocol::Tcp,
                        local: stream.local_addr()?,
                        remote: stream.peer_addr()?,
                    });
                    return Ok(BufReader::new(stream));
                }
                Err(error) => last_error = Some(error),
            }
        }
        Err(last_error.context("no addresses for selected hop")?.into())
    }
}
