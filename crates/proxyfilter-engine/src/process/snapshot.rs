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
        /// Down and up rate, then down and up total.
        traffic: [u64; 4],
    }
    // One row per program file. Processes whose file the system will not tell
    // come last, to join a copy of the same name when there is one.
    let mut apps: Vec<AppAcc> = Vec::new();
    let mut place: HashMap<(String, String), usize> = HashMap::new();
    let mut by_name: HashMap<String, usize> = HashMap::new();
    let (known, unknown): (Vec<_>, Vec<_>) = processes.iter().partition(|p| !p.path.is_empty());

    for p in known.into_iter().chain(unknown) {
        let name = p.name.trim().to_ascii_lowercase();
        if name.is_empty() {
            continue;
        }
        let key = (name.clone(), file_key(&p.path));
        let found = place.get(&key).copied().or_else(|| {
            p.path
                .is_empty()
                .then(|| by_name.get(&name).copied())
                .flatten()
        });
        let at = found.unwrap_or_else(|| {
            apps.push(AppAcc {
                name: p.name.clone(),
                path: p.path.clone(),
                pids: Vec::new(),
                proxy_core: p.is_proxy_core,
                socket_count: 0,
                ports: BTreeSet::new(),
                nics: BTreeSet::new(),
                traffic: [0; 4],
            });
            place.insert(key, apps.len() - 1);
            by_name.entry(name).or_insert(apps.len() - 1);
            apps.len() - 1
        });
        let acc = &mut apps[at];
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

    // Traffic goes to the file it was counted for, else to one copy of the name,
    // so no byte shows twice.
    for app in telemetry_apps {
        let name = app.process_name.trim().to_ascii_lowercase();
        let Some(at) = place
            .get(&(name.clone(), file_key(&app.process_path)))
            .or_else(|| by_name.get(&name))
        else {
            continue;
        };
        let add = [app.down_bps, app.up_bps, app.down_bytes, app.up_bytes];
        for (total, more) in apps[*at].traffic.iter_mut().zip(add) {
            *total = total.saturating_add(more);
        }
    }

    let mut rows: Vec<AppProcessSnapshot> = apps
        .into_iter()
        .map(|acc| {
            let [down_bps, up_bps, down_bytes, up_bytes] = acc.traffic;
            // Sort non-listening remote ports before local listen ports.
            let mut ports: Vec<AppPortEntry> = acc.ports.into_iter().collect();
            ports.sort_by_key(|e| (e.is_listen, e.port));
            ports.truncate(16);
            AppProcessSnapshot {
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
            }
        })
        .collect();

    rows.sort_by(|a, b| {
        b.total_bps()
            .cmp(&a.total_bps())
            .then_with(|| b.total_bytes().cmp(&a.total_bytes()))
            .then_with(|| b.socket_count.cmp(&a.socket_count))
            .then_with(|| b.proxy_core.cmp(&a.proxy_core))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| file_key(&a.path).cmp(&file_key(&b.path)))
    });
    rows
}

/// A program file as rules compare it: no case, either slash.
fn file_key(path: &str) -> String {
    path.trim().to_lowercase().replace('\\', "/")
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

    #[test]
    fn two_files_of_one_name_are_two_rows_and_no_traffic_shows_twice() {
        let proc = |pid: u32, path: &str| RunningProcessInfo {
            pid,
            name: "devin.exe".into(),
            path: path.into(),
            is_proxy_core: false,
        };
        let app = r"C:\Programs\Devin\Devin.exe";
        let tool = r"C:\Programs\devin\bin\devin.exe";
        // The second process of the app holds the socket, and one process will
        // not tell its file.
        let procs = [proc(1, ""), proc(2, app), proc(3, app), proc(4, tool)];
        let conns = ConnectionTable {
            items: vec![SystemConnection {
                protocol: TransportProtocol::Tcp,
                local: "127.0.0.1:50000".parse().unwrap(),
                remote: Some("127.0.0.1:443".parse().unwrap()),
                state: Some(SocketState::Established),
                pid: 3,
                process: "Devin.exe".into(),
            }],
            truncated: false,
            unknown_owners: 0,
        };
        let used = |path: &str, down_bytes: u64| AppUsageSummary {
            process_name: "devin.exe".into(),
            process_path: path.into(),
            active_conns: 1,
            total_conns: 1,
            up_bytes: 0,
            down_bytes,
            up_bps: 0,
            down_bps: 0,
            primary_action: "Direct".into(),
        };
        let rows = build_app_snapshot(&procs, &conns, &[], &[used(tool, 50), used("", 7)]);
        assert_eq!(rows.len(), 2);
        let row = |path: &str| rows.iter().find(|r| r.path == path).unwrap();
        assert_eq!(row(app).pids, [2, 3, 1]);
        assert_eq!(row(app).socket_count, 1);
        assert_eq!(row(tool).pids, [4]);
        assert_eq!(rows.iter().map(|r| r.down_bytes).sum::<u64>(), 57);
        assert_eq!(row(tool).down_bytes, 50);
    }
}
