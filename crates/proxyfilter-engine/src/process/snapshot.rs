//! One-shot enriched process snapshot combining running executables, live kernel
//! sockets (ports + bound NIC names), and instantaneous telemetry traffic rates.
use super::{list_running_processes, RunningProcessInfo};
use crate::connections::{list_system_connections, ConnectionTable, SocketState};
use crate::nic::list_system_interfaces;
use proxyfilter_core::{AppUsageSummary, NetworkInterfaceInfo, TransportProtocol};
use std::collections::{BTreeSet, HashMap};
use std::net::IpAddr;

/// Distinct port+protocol pair observed in active kernel sockets for an application.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(serde::Deserialize))]
pub struct AppPortEntry {
    pub protocol: TransportProtocol,
    pub port: u16,
    pub is_listen: bool,
}

/// One aggregated application row from a point-in-time snapshot capture.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(serde::Deserialize))]
pub struct AppProcessSnapshot {
    pub name: String,
    pub path: String,
    pub pids: Vec<u32>,
    pub proxy_core: bool,
    pub down_bps: u64,
    pub up_bps: u64,
    pub down_bytes: u64,
    pub up_bytes: u64,
    pub socket_count: usize,
    pub ports: Vec<AppPortEntry>,
    pub interfaces: Vec<String>,
}

impl AppProcessSnapshot {
    pub fn total_bps(&self) -> u64 {
        self.down_bps.saturating_add(self.up_bps)
    }

    pub fn total_bytes(&self) -> u64 {
        self.down_bytes.saturating_add(self.up_bytes)
    }
}

/// Capture ONE frozen system snapshot on a blocking thread: running processes +
/// kernel TCP/UDP socket table + active NICs + current telemetry app rates.
pub fn capture_app_snapshot(telemetry_apps: &[AppUsageSummary]) -> Vec<AppProcessSnapshot> {
    let procs = list_running_processes();
    let conns = list_system_connections().unwrap_or_default();
    let nics = list_system_interfaces();
    build_app_snapshot(&procs, &conns, &nics, telemetry_apps)
}

/// Pure snapshot aggregator and traffic-rate-first sorter (unit testable without OS hooks).
pub fn build_app_snapshot(
    processes: &[RunningProcessInfo],
    conns: &ConnectionTable,
    interfaces: &[NetworkInterfaceInfo],
    telemetry_apps: &[AppUsageSummary],
) -> Vec<AppProcessSnapshot> {
    let ip_to_nic = build_ip_nic_map(interfaces);

    let mut telemetry_map: HashMap<String, (u64, u64, u64, u64)> =
        HashMap::with_capacity(telemetry_apps.len());
    for app in telemetry_apps {
        let key = app.process_name.trim().to_ascii_lowercase();
        if key.is_empty() {
            continue;
        }
        let entry = telemetry_map.entry(key).or_default();
        entry.0 = entry.0.saturating_add(app.down_bps);
        entry.1 = entry.1.saturating_add(app.up_bps);
        entry.2 = entry.2.saturating_add(app.down_bytes);
        entry.3 = entry.3.saturating_add(app.up_bytes);
    }

    struct SocketAgg {
        count: usize,
        ports: BTreeSet<AppPortEntry>,
        nics: BTreeSet<String>,
    }
    let mut by_pid: HashMap<u32, SocketAgg> = HashMap::new();
    for c in &conns.items {
        if c.pid == 0 {
            continue;
        }
        let agg = by_pid.entry(c.pid).or_insert_with(|| SocketAgg {
            count: 0,
            ports: BTreeSet::new(),
            nics: BTreeSet::new(),
        });
        agg.count += 1;
        if let Some(remote) = c.remote {
            if remote.port() != 0 {
                agg.ports.insert(AppPortEntry {
                    protocol: c.protocol,
                    port: remote.port(),
                    is_listen: false,
                });
            }
        } else if c.local.port() != 0 {
            agg.ports.insert(AppPortEntry {
                protocol: c.protocol,
                port: c.local.port(),
                is_listen: matches!(c.state, Some(SocketState::Listen)),
            });
        }
        if let Some(nic_label) = resolve_local_nic(c.local.ip(), &ip_to_nic) {
            agg.nics.insert(nic_label);
        }
    }

    struct AppAcc {
        name: String,
        path: String,
        pids: Vec<u32>,
        proxy_core: bool,
        socket_count: usize,
        ports: BTreeSet<AppPortEntry>,
        nics: BTreeSet<String>,
    }
    let mut order: Vec<String> = Vec::new();
    let mut apps: HashMap<String, AppAcc> = HashMap::new();

    for p in processes {
        let key = p.name.trim().to_ascii_lowercase();
        if key.is_empty() {
            continue;
        }
        let acc = apps.entry(key.clone()).or_insert_with(|| {
            order.push(key);
            AppAcc {
                name: p.name.clone(),
                path: p.path.clone(),
                pids: Vec::new(),
                proxy_core: p.is_proxy_core,
                socket_count: 0,
                ports: BTreeSet::new(),
                nics: BTreeSet::new(),
            }
        });
        if acc.path.is_empty() && !p.path.is_empty() {
            acc.path = p.path.clone();
        }
        acc.proxy_core |= p.is_proxy_core;
        if !acc.pids.contains(&p.pid) {
            acc.pids.push(p.pid);
            if let Some(sock) = by_pid.get(&p.pid) {
                acc.socket_count += sock.count;
                for port in &sock.ports {
                    if acc.ports.len() < 24 {
                        acc.ports.insert(*port);
                    }
                }
                for nic in &sock.nics {
                    if acc.nics.len() < 8 {
                        acc.nics.insert(nic.clone());
                    }
                }
            }
        }
    }

    let mut rows: Vec<AppProcessSnapshot> = order
        .into_iter()
        .filter_map(|key| {
            let acc = apps.remove(&key)?;
            let (down_bps, up_bps, down_bytes, up_bytes) =
                telemetry_map.get(&key).copied().unwrap_or_default();
            // Sort non-listening remote ports before local listen ports.
            let mut ports: Vec<AppPortEntry> = acc.ports.into_iter().collect();
            ports.sort_by_key(|e| (e.is_listen, e.port));
            ports.truncate(16);
            Some(AppProcessSnapshot {
                name: acc.name,
                path: acc.path,
                pids: acc.pids,
                proxy_core: acc.proxy_core,
                down_bps,
                up_bps,
                down_bytes,
                up_bytes,
                socket_count: acc.socket_count,
                ports,
                interfaces: acc.nics.into_iter().collect(),
            })
        })
        .collect();

    rows.sort_by(|a, b| {
        b.total_bps()
            .cmp(&a.total_bps())
            .then_with(|| b.total_bytes().cmp(&a.total_bytes()))
            .then_with(|| b.socket_count.cmp(&a.socket_count))
            .then_with(|| b.proxy_core.cmp(&a.proxy_core))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    rows
}

fn build_ip_nic_map(interfaces: &[NetworkInterfaceInfo]) -> HashMap<IpAddr, String> {
    let mut map = HashMap::new();
    for nic in interfaces {
        let label = if !nic.friendly_name.is_empty() {
            nic.friendly_name.clone()
        } else if !nic.name.is_empty() {
            nic.name.clone()
        } else {
            continue;
        };
        for raw in nic.ipv4.iter().chain(nic.ipv6.iter()) {
            let clean = raw
                .split('/')
                .next()
                .unwrap_or(raw)
                .split('%')
                .next()
                .unwrap_or(raw)
                .trim();
            if let Ok(ip) = clean.parse::<IpAddr>() {
                map.entry(ip.to_canonical())
                    .or_insert_with(|| label.clone());
            }
        }
    }
    map
}

fn resolve_local_nic(local: IpAddr, map: &HashMap<IpAddr, String>) -> Option<String> {
    let ip = local.to_canonical();
    if let Some(name) = map.get(&ip) {
        return Some(name.clone());
    }
    if ip.is_loopback() {
        return Some("Loopback".to_string());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connections::SystemConnection;

    fn nic(name: &str, ip: &str) -> NetworkInterfaceInfo {
        NetworkInterfaceInfo {
            id: name.into(),
            luid: 1,
            if_index: 1,
            name: name.into(),
            friendly_name: name.into(),
            ipv4: vec![ip.into()],
            ipv6: vec![],
            gateway: None,
            mac: None,
            speed_mbps: 1000,
            is_up: true,
            is_physical: true,
        }
    }

    #[test]
    fn snapshot_sorts_live_traffic_rate_first_and_extracts_ports_and_nics() {
        let procs = vec![
            RunningProcessInfo {
                pid: 100,
                name: "idle.exe".into(),
                path: r"C:\idle.exe".into(),
                is_proxy_core: false,
            },
            RunningProcessInfo {
                pid: 200,
                name: "chrome.exe".into(),
                path: r"C:\chrome.exe".into(),
                is_proxy_core: false,
            },
            RunningProcessInfo {
                pid: 201,
                name: "chrome.exe".into(),
                path: r"C:\chrome.exe".into(),
                is_proxy_core: false,
            },
            RunningProcessInfo {
                pid: 300,
                name: "steam.exe".into(),
                path: r"C:\steam.exe".into(),
                is_proxy_core: false,
            },
        ];
        let conns = ConnectionTable {
            items: vec![
                SystemConnection {
                    protocol: TransportProtocol::Tcp,
                    local: "192.168.1.20:51000".parse().unwrap(),
                    remote: Some("1.1.1.1:443".parse().unwrap()),
                    state: Some(SocketState::Established),
                    pid: 200,
                    process: "chrome.exe".into(),
                },
                SystemConnection {
                    protocol: TransportProtocol::Udp,
                    local: "127.0.0.1:5353".parse().unwrap(),
                    remote: None,
                    state: None,
                    pid: 201,
                    process: "chrome.exe".into(),
                },
            ],
            truncated: false,
            unknown_owners: 0,
        };
        let nics = vec![nic("WLAN", "192.168.1.20")];
        let telemetry = vec![
            AppUsageSummary {
                process_name: "chrome.exe".into(),
                process_path: String::new(),
                active_conns: 1,
                total_conns: 5,
                up_bytes: 100,
                down_bytes: 500,
                up_bps: 100,
                down_bps: 400,
                primary_action: "Proxy".into(),
            },
            AppUsageSummary {
                process_name: "steam.exe".into(),
                process_path: String::new(),
                active_conns: 2,
                total_conns: 10,
                up_bytes: 5000,
                down_bytes: 90000,
                up_bps: 2000,
                down_bps: 8000,
                primary_action: "Direct".into(),
            },
        ];

        let rows = build_app_snapshot(&procs, &conns, &nics, &telemetry);
        assert_eq!(rows.len(), 3);
        // steam.exe has 10_000 bps -> must be #1; chrome.exe has 500 bps -> #2; idle.exe -> #3.
        assert_eq!(rows[0].name, "steam.exe");
        assert_eq!(rows[1].name, "chrome.exe");
        assert_eq!(rows[2].name, "idle.exe");
        assert_eq!(rows[1].pids, vec![200, 201]);
        assert_eq!(rows[1].socket_count, 2);
        assert_eq!(rows[1].interfaces, vec!["Loopback", "WLAN"]);
        assert_eq!(rows[1].ports[0].port, 443);
        assert_eq!(rows[1].ports[0].protocol, TransportProtocol::Tcp);
    }
}
