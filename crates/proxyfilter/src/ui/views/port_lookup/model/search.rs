//! Compile the search once per edit. Endpoint predicates in a query must all
//! hold on the same side of the socket, even when searching both sides.
use super::{common, lookup, role_text, tr, SocketAddr, SystemConnection};
use crate::ui::views::port_lookup::state::port_range;
use ipnet::IpNet;
use proxyfilter_engine::connections::PortRange;
use proxyfilter_engine::SocketState;
use std::net::IpAddr;

enum Term {
    Number(u32),
    Pid(u32),
    Ports(PortRange),
    Address(IpAddr),
    Endpoint(SocketAddr),
    Network(IpNet),
    Protocol(&'static str),
    State(SocketState),
    Text(String),
}

pub(in crate::ui::views::port_lookup) struct Search(Vec<Term>);

impl Search {
    pub(in crate::ui::views::port_lookup) fn parse(text: &str) -> Result<Self, &'static str> {
        text.split_whitespace()
            .map(Term::parse)
            .collect::<Result<_, _>>()
            .map(Self)
    }

    pub(in crate::ui::views::port_lookup) fn matches(
        &self,
        item: &SystemConnection,
        side: SocketAddr,
    ) -> bool {
        self.0.iter().all(|term| match term {
            Term::Number(n) => *n == item.pid || *n == u32::from(side.port()),
            Term::Pid(pid) => *pid == item.pid,
            Term::Ports(ports) => ports.contains(side.port()),
            Term::Address(ip) => side.ip().to_canonical() == ip.to_canonical(),
            Term::Endpoint(addr) => {
                side.port() == addr.port() && side.ip().to_canonical() == addr.ip().to_canonical()
            }
            Term::Network(net) => {
                net.contains(&side.ip()) || net.contains(&side.ip().to_canonical())
            }
            Term::Protocol(proto) => item.protocol.label().eq_ignore_ascii_case(proto),
            Term::State(state) => item.state == Some(*state),
            Term::Text(needle) => {
                let name = if lookup::owner_known(item) {
                    item.process.as_str()
                } else {
                    common::unknown_process()
                };
                name.to_lowercase().contains(needle)
                    || role_text(item.protocol, item.state.map(|state| state as u8))
                        .to_lowercase()
                        .contains(needle)
                    || (needle.contains(['.', ':']) && side.to_string().contains(needle))
            }
        })
    }
}

impl Term {
    fn parse(raw: &str) -> Result<Self, &'static str> {
        let lower = raw.to_lowercase();
        let text = lower.as_str();
        let digits = |value: &str| !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit());
        let pid = |value: &str| value.parse::<u32>().map_err(|_| tr::invalid_pid());
        if let Some(value) = text.strip_prefix("pid:") {
            return pid(value).map(Self::Pid);
        }
        if digits(text) {
            return pid(text).map(Self::Number);
        }
        if let Ok(ip) = text.parse() {
            return Ok(Self::Address(ip));
        }
        if let Ok(addr) = text.parse::<SocketAddr>() {
            return if addr.port() == 0 {
                Err(tr::invalid_port())
            } else {
                Ok(Self::Endpoint(addr))
            };
        }
        if text.contains('/') {
            return text
                .parse()
                .map(Self::Network)
                .map_err(|_| tr::err_malformed());
        }
        let port = text
            .strip_prefix(':')
            .or_else(|| text.strip_prefix("port:"));
        let value = port.unwrap_or(text);
        if let Some((start, end)) = value.split_once('-') {
            if port.is_some() || (digits(start) && (digits(end) || end.is_empty())) {
                if !digits(start) || !digits(end) {
                    return Err(tr::invalid_port());
                }
                return port_range(start, end).map(Self::Ports);
            }
        }
        if let Some(value) = port {
            if !digits(value) {
                return Err(tr::invalid_port());
            }
            return port_range(value, "").map(Self::Ports);
        }
        Ok(match text {
            "tcp" => Self::Protocol("TCP"),
            "udp" => Self::Protocol("UDP"),
            "listen" | "listening" => Self::State(SocketState::Listen),
            "established" => Self::State(SocketState::Established),
            "connecting" => Self::State(SocketState::Connecting),
            "closing" => Self::State(SocketState::Closing),
            _ => Self::Text(lower),
        })
    }
}
