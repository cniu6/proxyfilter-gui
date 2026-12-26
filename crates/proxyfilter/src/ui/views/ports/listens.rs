//! The set of addresses a port listens on, as the editor's cards change it.
use super::validate;
use proxyfilter_core::{PortListen, ProxyPort, MAX_PORT_LISTENS};
use std::net::{IpAddr, SocketAddr};

/// One address and the adapter it belongs to; loopback has none.
pub(super) type Listen = (IpAddr, Option<String>);

/// The draft's addresses, the one in the text field first.
pub(super) fn of(text: &str, nic_id: Option<&str>, more: &[PortListen]) -> Vec<Listen> {
    let first = validate::parse_listen(text).map(|(ip, _)| (ip, nic_id.map(str::to_owned)));
    first
        .into_iter()
        .chain(more.iter().map(|m| (m.addr, m.nic_id.clone())))
        .collect()
}

/// Add an address, or remove it while another one remains.
pub(super) fn toggle(listens: &mut Vec<Listen>, target: Listen) {
    match listens.iter().position(|l| *l == target) {
        Some(at) if listens.len() > 1 => {
            listens.remove(at);
        }
        Some(_) => {}
        None if listens.len() < MAX_PORT_LISTENS => listens.push(target),
        None => {}
    }
}

/// The loopback card stands for whichever loopback address is listed.
pub(super) fn toggle_loopback(listens: &mut Vec<Listen>) {
    let listed = listens
        .iter()
        .find(|(ip, nic)| ip.is_loopback() && nic.is_none())
        .cloned();
    let target = listed.unwrap_or((IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), None));
    toggle(listens, target);
}

/// Every address of the port as text.
pub(super) fn addresses(port: &ProxyPort) -> Vec<String> {
    port.addresses().iter().map(SocketAddr::to_string).collect()
}

fn same_listen_addr(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim(), b.trim());
    match (a.parse::<SocketAddr>(), b.parse::<SocketAddr>()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Whether saving changes who may reach an address that is already served, so
/// its listener has to stop first.
pub(super) fn sources_changed(old: &ProxyPort, new: &ProxyPort) -> bool {
    if old.allowed_clients != new.allowed_clients {
        return true;
    }
    if old.more_listen.is_empty() && new.more_listen.is_empty() {
        return old.listen_nic_id != new.listen_nic_id;
    }
    let (Ok(old), Ok(new)) = (old.endpoints(), new.endpoints()) else {
        return true;
    };
    old.iter().any(|o| {
        new.iter().any(|n| {
            same_listen_addr(&n.listen_addr, &o.listen_addr) && n.listen_nic_id != o.listen_nic_id
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn pressing_cards_adds_and_removes_but_keeps_one() {
        let mut listens = of("127.0.0.1:80", None, &[]);
        let lan: Listen = (ip("192.0.2.5"), Some("eth0".into()));
        toggle(&mut listens, lan.clone());
        assert_eq!(listens.len(), 2);
        toggle_loopback(&mut listens);
        assert_eq!(listens, vec![lan.clone()]);
        toggle(&mut listens, lan.clone());
        assert_eq!(listens, vec![lan]);
        toggle_loopback(&mut listens);
        assert_eq!(listens.len(), 2);
    }

    #[test]
    fn adding_an_address_does_not_count_as_changing_sources() {
        let old = ProxyPort {
            listen_addr: "192.0.2.5:80".into(),
            listen_nic_id: Some("eth0".into()),
            allowed_clients: vec!["192.0.2.9".into()],
            ..ProxyPort::default()
        };
        let mut new = old.clone();
        new.more_listen.push(PortListen {
            addr: ip("127.0.0.1"),
            nic_id: None,
        });
        assert!(!sources_changed(&old, &new));
        new.listen_nic_id = Some("eth1".into());
        assert!(sources_changed(&old, &new));
    }

    #[test]
    fn equivalent_ipv6_spellings_and_whitespace_match_when_detecting_source_changes() {
        assert!(same_listen_addr("[::1]:1080", "[0:0:0:0:0:0:0:1]:1080"));
        assert!(same_listen_addr(" 192.0.2.5:80 ", "192.0.2.5:80"));
        assert!(same_listen_addr(" invalid:80 ", "invalid:80"));
        assert!(!same_listen_addr("[::1]:1080", "[::1]:1081"));

        let old = ProxyPort {
            listen_addr: "[2001:0db8::1]:80".into(),
            listen_nic_id: Some("eth0".into()),
            more_listen: vec![PortListen {
                addr: ip("127.0.0.1"),
                nic_id: None,
            }],
            allowed_clients: vec!["2001:db8::9".into()],
            ..ProxyPort::default()
        };
        let mut new = old.clone();
        new.listen_addr = "[2001:db8::1]:80".into();
        assert!(!sources_changed(&old, &new));
        new.listen_nic_id = Some("eth1".into());
        assert!(sources_changed(&old, &new));
    }
}
