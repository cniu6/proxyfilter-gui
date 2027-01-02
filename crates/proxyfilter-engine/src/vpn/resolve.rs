//! Names looked up through the VPN, with the resolvers the server handed out,
//! so that none of them is asked from this machine's own network.

use super::session::Session;
use crate::dns::wire;
use ring::rand::{SecureRandom, SystemRandom};
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

const TRY: Duration = Duration::from_secs(3);
/// Asked, through the VPN, when the server named no resolver.
const FALLBACK: [Ipv4Addr; 2] = [Ipv4Addr::new(1, 1, 1, 1), Ipv4Addr::new(8, 8, 8, 8)];

impl Session {
    /// The IPv4 address of `host`, as seen from the far side.
    pub(crate) async fn resolve(self: &Arc<Self>, host: &str) -> io::Result<Ipv4Addr> {
        if let Ok(ip) = host.parse::<IpAddr>() {
            return match ip.to_canonical() {
                IpAddr::V4(ip) => Ok(ip),
                IpAddr::V6(_) => Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "VPN 节点只支持 IPv4 目标",
                )),
            };
        }
        if let Some(ip) = self.remembered(host) {
            return Ok(ip);
        }
        let mut id = [0; 2];
        SystemRandom::new()
            .fill(&mut id)
            .map_err(|_| io::Error::from(io::ErrorKind::Other))?;
        let id = u16::from_be_bytes(id);
        let query = wire::build_query(id, host, 1)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "无效的域名"))?;
        let servers = match self.lease().dns.as_slice() {
            [] => &FALLBACK[..],
            servers => servers,
        };
        let socket = self.udp_bind()?;
        let mut reply = vec![0; 2048];
        let mut last_err = None;
        for server in servers.iter().cycle().take(servers.len() * 2) {
            let server = SocketAddr::from((*server, 53));
            socket.send_to(&query, server)?;
            let answer = async {
                loop {
                    let (n, from) = socket.recv_from(&mut reply).await?;
                    if from == server && wire::matches_question(&reply[..n], &query) {
                        return Ok::<usize, io::Error>(n);
                    }
                }
            };
            let n = match tokio::time::timeout(TRY, answer).await {
                Ok(Ok(n)) => n,
                Ok(Err(err)) => {
                    last_err = Some(err);
                    continue;
                }
                Err(_) => continue,
            };
            let found = wire::parse_response_addrs(&reply[..n])
                .ok()
                .and_then(|answers| {
                    answers.addrs.into_iter().find_map(|ip| match ip {
                        IpAddr::V4(ip) => Some(ip),
                        IpAddr::V6(_) => None,
                    })
                });
            if let Some(ip) = found {
                self.remember(host, ip);
                return Ok(ip);
            }
            last_err = Some(io::Error::new(
                io::ErrorKind::NotFound,
                format!("经 VPN 解析不到 {host}"),
            ));
        }
        Err(last_err.unwrap_or_else(|| {
            io::Error::new(io::ErrorKind::TimedOut, format!("经 VPN 解析 {host} 超时"))
        }))
    }
}
