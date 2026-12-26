//! What the web console listens on, kept in `web.json` beside the profile.
//!
//! The file holds the access token, so only its owner may read it. It is not
//! part of a profile: importing one never opens or moves this port.

use proxyfilter_core::NetworkInterfaceInfo;
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;

pub(crate) const DEFAULT_PORT: u16 = 8815;
/// More sockets than this is a typo, not a setup.
const MAX_LISTENERS: usize = 32;
const FILE: &str = "web.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct WebSettings {
    /// Off until the user turns it on.
    pub enabled: bool,
    /// Ports as typed, separated by commas.
    pub ports: String,
    /// IP or `IP:port` entries as typed, separated by commas.
    pub addresses: String,
    /// Ids of the adapters whose own addresses are listened on as well.
    pub adapters: Vec<String>,
    /// Secret a browser has to present. Made when the console is first enabled.
    pub token: String,
}

impl Default for WebSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            ports: DEFAULT_PORT.to_string(),
            addresses: String::new(),
            adapters: Vec::new(),
            token: String::new(),
        }
    }
}

/// The entry the user has to correct.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Invalid {
    Port(String),
    Address(String),
    TooMany,
}

/// Sockets to open, and saved adapters that have no usable address right now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Plan {
    pub listen: Vec<SocketAddr>,
    pub missing: Vec<String>,
}

impl Plan {
    /// Whether another machine can reach any of these sockets.
    #[cfg(test)]
    pub(crate) fn exposed(&self) -> bool {
        self.listen.iter().any(|addr| !addr.ip().is_loopback())
    }
}

fn entries(text: &str) -> impl Iterator<Item = &str> {
    // Chinese input methods type a full-width comma.
    text.split(|c: char| matches!(c, ',' | '，' | ';' | '；') || c.is_whitespace())
        .filter(|entry| !entry.is_empty())
}

pub(crate) fn parse_ports(text: &str) -> Result<Vec<u16>, Invalid> {
    let mut ports = Vec::new();
    for entry in entries(text) {
        match entry.parse::<u16>() {
            Ok(port) if port != 0 => {
                if !ports.contains(&port) {
                    ports.push(port);
                }
            }
            _ => return Err(Invalid::Port(entry.to_owned())),
        }
    }
    if ports.is_empty() {
        ports.push(DEFAULT_PORT);
    }
    Ok(ports)
}

fn parse_addresses(text: &str) -> Result<Vec<(IpAddr, Option<u16>)>, Invalid> {
    entries(text)
        .map(|entry| {
            let invalid = || Invalid::Address(entry.to_owned());
            if let Ok(socket) = entry.parse::<SocketAddr>() {
                return match socket.port() {
                    0 => Err(invalid()),
                    port => Ok((socket.ip(), Some(port))),
                };
            }
            let bare = entry
                .strip_prefix('[')
                .and_then(|rest| rest.strip_suffix(']'))
                .unwrap_or(entry);
            bare.parse::<IpAddr>()
                .map(|ip| (ip, None))
                .map_err(|_| invalid())
        })
        .collect()
}

fn adapter_ips(nic: &NetworkInterfaceInfo) -> impl Iterator<Item = IpAddr> + '_ {
    nic.ipv4
        .iter()
        .chain(&nic.ipv6)
        // Some platforms append the prefix length or a zone.
        .filter_map(|text| text.split(['/', '%']).next()?.parse::<IpAddr>().ok())
        // A link-local IPv6 address cannot be bound without its zone.
        .filter(|ip| !matches!(ip, IpAddr::V6(v6) if (v6.segments()[0] & 0xffc0) == 0xfe80))
}

/// Which sockets these settings stand for on this machine now.
///
/// This machine itself can always reach the console on every listed port, so
/// that naming one network card never locks the local browser out.
pub(crate) fn plan(settings: &WebSettings, nics: &[NetworkInterfaceInfo]) -> Result<Plan, Invalid> {
    let ports = parse_ports(&settings.ports)?;
    let mut wanted = Vec::new();
    for (ip, port) in parse_addresses(&settings.addresses)? {
        match port {
            Some(port) => wanted.push(SocketAddr::new(ip, port)),
            None => wanted.extend(ports.iter().map(|port| SocketAddr::new(ip, *port))),
        }
    }
    let mut missing = Vec::new();
    for id in &settings.adapters {
        let ips: Vec<_> = nics
            .iter()
            .filter(|nic| &nic.id == id && nic.is_up)
            .flat_map(adapter_ips)
            .collect();
        if ips.is_empty() {
            missing.push(id.clone());
        }
        for ip in ips {
            wanted.extend(ports.iter().map(|port| SocketAddr::new(ip, *port)));
        }
    }
    for port in &ports {
        wanted.push(SocketAddr::new(Ipv4Addr::LOCALHOST.into(), *port));
    }
    // `0.0.0.0` already contains every IPv4 address of that port.
    let any_v4: Vec<u16> = wanted
        .iter()
        .filter(|addr| addr.is_ipv4() && addr.ip().is_unspecified())
        .map(SocketAddr::port)
        .collect();
    wanted.retain(|addr| {
        !(addr.is_ipv4() && !addr.ip().is_unspecified() && any_v4.contains(&addr.port()))
    });
    // `[::]` goes first: where it takes IPv4 too, the later IPv4 sockets of its
    // port report "in use", which the server then knows to be covered.
    wanted.sort_by_key(|addr| !(addr.is_ipv6() && addr.ip().is_unspecified()));
    let mut listen = Vec::new();
    for addr in wanted {
        if !listen.contains(&addr) {
            listen.push(addr);
        }
    }
    if listen.len() > MAX_LISTENERS {
        return Err(Invalid::TooMany);
    }
    Ok(Plan { listen, missing })
}

pub(crate) fn load(data_dir: &Path) -> std::io::Result<WebSettings> {
    match std::fs::read(data_dir.join(FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(std::io::Error::other),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(WebSettings::default()),
        Err(error) => Err(error),
    }
}

/// Replace the file in one step, readable by its owner alone.
pub(crate) fn save(data_dir: &Path, settings: &WebSettings) -> std::io::Result<()> {
    let bytes = serde_json::to_vec_pretty(settings).map_err(std::io::Error::other)?;
    let staged = data_dir.join("web.json.tmp");
    crate::core::write_private(&staged, &bytes)?;
    std::fs::rename(staged, data_dir.join(FILE))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nic(id: &str, up: bool, v4: &[&str], v6: &[&str]) -> NetworkInterfaceInfo {
        NetworkInterfaceInfo {
            id: id.into(),
            luid: 0,
            if_index: 1,
            name: id.into(),
            friendly_name: id.into(),
            ipv4: v4.iter().map(|ip| ip.to_string()).collect(),
            ipv6: v6.iter().map(|ip| ip.to_string()).collect(),
            gateway: None,
            mac: None,
            speed_mbps: 0,
            is_up: up,
            is_physical: true,
        }
    }

    fn settings(ports: &str, addresses: &str, adapters: &[&str]) -> WebSettings {
        WebSettings {
            ports: ports.into(),
            addresses: addresses.into(),
            adapters: adapters.iter().map(|id| id.to_string()).collect(),
            ..WebSettings::default()
        }
    }

    fn listened(plan: &Plan) -> Vec<String> {
        plan.listen.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_new_installation_is_off_and_local_only() {
        let settings = WebSettings::default();
        assert!(!settings.enabled);
        let plan = plan(&settings, &[]).unwrap();
        assert_eq!(listened(&plan), ["127.0.0.1:8815"]);
        assert!(!plan.exposed());
    }

    #[test]
    fn several_addresses_and_ports_are_separated_by_either_comma() {
        let plan = plan(
            &settings("8815, 9000", "192.168.1.5，10.0.0.2:7000,[fd00::1]", &[]),
            &[],
        )
        .unwrap();
        assert_eq!(
            listened(&plan),
            [
                "192.168.1.5:8815",
                "192.168.1.5:9000",
                "10.0.0.2:7000",
                "[fd00::1]:8815",
                "[fd00::1]:9000",
                "127.0.0.1:8815",
                "127.0.0.1:9000",
            ]
        );
        assert!(plan.exposed());
    }

    #[test]
    fn chosen_adapters_add_their_own_addresses() {
        let nics = [
            nic("lan", true, &["192.168.1.5/24"], &["fe80::1", "fd00::5"]),
            nic("wifi", false, &["10.0.0.9"], &[]),
        ];
        let plan = plan(&settings("8815", "", &["lan", "wifi", "gone"]), &nics).unwrap();
        assert_eq!(
            listened(&plan),
            ["192.168.1.5:8815", "[fd00::5]:8815", "127.0.0.1:8815"]
        );
        assert_eq!(plan.missing, ["wifi", "gone"]);
    }

    #[test]
    fn a_wildcard_replaces_the_single_addresses_of_its_port() {
        let plan = plan(&settings("8815", "192.168.1.5, 0.0.0.0", &[]), &[]).unwrap();
        assert_eq!(listened(&plan), ["0.0.0.0:8815"]);
        assert!(plan.exposed());
    }

    #[test]
    fn what_cannot_be_read_is_named() {
        let bad = |ports, addresses| plan(&settings(ports, addresses, &[]), &[]).unwrap_err();
        assert_eq!(bad("0", ""), Invalid::Port("0".into()));
        assert_eq!(bad("70000", ""), Invalid::Port("70000".into()));
        assert_eq!(
            bad("8815", "example.com"),
            Invalid::Address("example.com".into())
        );
        assert_eq!(
            bad("8815", "1.2.3.4:0"),
            Invalid::Address("1.2.3.4:0".into())
        );
        let many: Vec<_> = (1..=40).map(|port| port.to_string()).collect();
        assert_eq!(
            plan(&settings(&many.join(","), "", &[]), &[]),
            Err(Invalid::TooMany)
        );
    }

    #[test]
    fn saved_settings_come_back_and_only_the_owner_can_read_them() {
        let dir = std::env::temp_dir().join(format!("pf-web-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let _ = std::fs::remove_file(dir.join(FILE));
        assert_eq!(load(&dir).unwrap(), WebSettings::default());
        let mut wanted = settings("9001", "127.0.0.2", &["lan"]);
        wanted.enabled = true;
        wanted.token = "secret".into();
        save(&dir, &wanted).unwrap();
        assert_eq!(load(&dir).unwrap(), wanted);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join(FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
