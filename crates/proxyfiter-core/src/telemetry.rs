use crate::model::{
    AppUsageSummary, ConnectionRecord, ConnectionState, EngineMode, TransportProtocol,
};
use dashmap::DashMap;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};

const RING_CAPACITY: usize = 2048;
const CHART_POINTS: usize = 60;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThroughputPoint {
    pub tick_label: String,
    pub up_kbps: f64,
    pub down_kbps: f64,
    pub direct_kbps: f64,
    pub proxy_kbps: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelemetrySnapshot {
    pub total_up_bytes: u64,
    pub total_down_bytes: u64,
    pub current_up_bps: u64,
    pub current_down_bps: u64,
    pub active_connections: usize,
    pub total_connections: u64,
    pub avg_rule_eval_ns: u64,
    pub daemon_rss_kb: u64,
    pub history: Vec<ThroughputPoint>,
    pub recent_connections: Vec<ConnectionRecord>,
    pub app_summaries: Vec<AppUsageSummary>,
}

struct AppCounters {
    process_name: String,
    process_path: String,
    active_conns: AtomicU64,
    total_conns: AtomicU64,
    up_bytes: AtomicU64,
    down_bytes: AtomicU64,
    primary_action: RwLock<String>,
}

/// Ultra-low-overhead in-memory telemetry store.
/// Hot packet/connection paths use atomics and bounded ring buffers;
/// disk persistence is decoupled and runs asynchronously at coarse intervals.
pub struct TelemetryStore {
    total_up: AtomicU64,
    total_down: AtomicU64,
    current_up_bps: AtomicU64,
    current_down_bps: AtomicU64,
    total_conns: AtomicU64,
    active_conns: AtomicU64,
    eval_ns_sum: AtomicU64,
    eval_count: AtomicU64,
    recent_ring: RwLock<VecDeque<ConnectionRecord>>,
    throughput_ring: RwLock<VecDeque<ThroughputPoint>>,
    app_map: DashMap<String, AppCounters>,
    live_up_window: AtomicU64,
    live_down_window: AtomicU64,
    daemon_rss_kb: AtomicU64,
}

impl Default for TelemetryStore {
    fn default() -> Self {
        Self::new()
    }
}

impl TelemetryStore {
    pub fn new() -> Self {
        let mut history = VecDeque::with_capacity(CHART_POINTS);
        for i in 0..CHART_POINTS {
            history.push_back(ThroughputPoint {
                tick_label: format!("-{}s", CHART_POINTS - i),
                up_kbps: 0.0,
                down_kbps: 0.0,
                direct_kbps: 0.0,
                proxy_kbps: 0.0,
            });
        }
        Self {
            total_up: AtomicU64::new(0),
            total_down: AtomicU64::new(0),
            current_up_bps: AtomicU64::new(0),
            current_down_bps: AtomicU64::new(0),
            total_conns: AtomicU64::new(0),
            active_conns: AtomicU64::new(0),
            eval_ns_sum: AtomicU64::new(0),
            eval_count: AtomicU64::new(0),
            recent_ring: RwLock::new(VecDeque::with_capacity(RING_CAPACITY)),
            throughput_ring: RwLock::new(history),
            app_map: DashMap::new(),
            live_up_window: AtomicU64::new(0),
            live_down_window: AtomicU64::new(0),
            daemon_rss_kb: AtomicU64::new(0),
        }
    }

    pub fn set_process_rss_kb(&self, rss_kb: u64) {
        self.daemon_rss_kb.store(rss_kb, Ordering::Relaxed);
    }

    pub fn add_live_bytes(&self, up: u64, down: u64) {
        self.total_up.fetch_add(up, Ordering::Relaxed);
        self.total_down.fetch_add(down, Ordering::Relaxed);
        self.live_up_window.fetch_add(up, Ordering::Relaxed);
        self.live_down_window.fetch_add(down, Ordering::Relaxed);
    }

    pub fn drain_live_window_kbps(&self) -> (f64, f64) {
        let up = self.live_up_window.swap(0, Ordering::Relaxed);
        let down = self.live_down_window.swap(0, Ordering::Relaxed);
        (up as f64 / 1024.0, down as f64 / 1024.0)
    }

    pub fn clear_all(&self) {
        self.total_up.store(0, Ordering::Relaxed);
        self.total_down.store(0, Ordering::Relaxed);
        self.current_up_bps.store(0, Ordering::Relaxed);
        self.current_down_bps.store(0, Ordering::Relaxed);
        self.total_conns.store(0, Ordering::Relaxed);
        self.active_conns.store(0, Ordering::Relaxed);
        self.eval_ns_sum.store(0, Ordering::Relaxed);
        self.eval_count.store(0, Ordering::Relaxed);
        self.recent_ring.write().clear();
        self.app_map.clear();
    }

    /// Seed deterministic demo telemetry so GUI & CLI have rich visual baseline immediately on launch
    pub fn seed_demo_data(&self) {
        let samples = [
            (
                10420,
                "chrome.exe",
                "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
                TransportProtocol::Quic,
                "www.youtube.com",
                443,
                "浏览器 TCP+UDP/QUIC 全协议分流",
                "代理 -> hk-socks5",
                EngineMode::Tun,
                "Wintun-ProxyFiter",
                2_480_000,
                48_920_000,
                29,
                ConnectionState::Active,
            ),
            (
                8812,
                "cargo.exe",
                "C:\\Users\\dev\\.cargo\\bin\\cargo.exe",
                TransportProtocol::Tcp,
                "static.crates.io",
                443,
                "开发工具链智能代理 (Cargo/Git/Cursor)",
                "代理 -> hk-socks5",
                EngineMode::WinDivert,
                "Ethernet0",
                640_000,
                18_350_000,
                31,
                ConnectionState::Active,
            ),
            (
                15320,
                "cs2.exe",
                "D:\\Steam\\steamapps\\common\\Counter-Strike 2\\cs2.exe",
                TransportProtocol::Udp,
                "155.133.244.71",
                27015,
                "竞技游戏指定千兆有线网卡直连 (防反作弊/不断链)",
                "指定网卡直连 -> nic-eth0",
                EngineMode::DirectNic,
                "Intel I225-V 2.5G",
                1_920_000,
                5_410_000,
                14,
                ConnectionState::Active,
            ),
            (
                6104,
                "git-remote-https.exe",
                "C:\\Program Files\\Git\\mingw64\\bin\\git-remote-https.exe",
                TransportProtocol::Tcp,
                "github.com",
                443,
                "开发工具链智能代理 (Cargo/Git/Cursor)",
                "代理 -> hk-socks5",
                EngineMode::WinDivert,
                "Ethernet0",
                312_000,
                4_120_000,
                33,
                ConnectionState::Closed,
            ),
            (
                4408,
                "svchost.exe",
                "C:\\Windows\\System32\\svchost.exe",
                TransportProtocol::Udp,
                "192.168.1.1",
                53,
                "内网/回环地址自动直连",
                "直连 (默认网卡)",
                EngineMode::DirectNic,
                "Intel I225-V 2.5G",
                84_000,
                192_000,
                2,
                ConnectionState::Active,
            ),
        ];

        for (idx, s) in samples.into_iter().enumerate() {
            self.record_connection(
                ConnectionRecord {
                    id: (idx + 1) as u64,
                    timestamp_ms: 1_765_530_000_000 + (idx as u64 * 1200),
                    pid: s.0,
                    process_name: s.1.to_string(),
                    process_path: s.2.to_string(),
                    protocol: s.3,
                    is_ipv6: false,
                    src_addr: "192.168.1.105:54321".to_string(),
                    dst_host: s.4.to_string(),
                    dst_ip: None,
                    dst_port: s.5,
                    rule_name: s.6.to_string(),
                    action_label: s.7.to_string(),
                    engine_used: s.8,
                    nic_name: s.9.to_string(),
                    up_bytes: s.10,
                    down_bytes: s.11,
                    rtt_ms: s.12,
                    lifetime_ms: 820 + (idx as u64 * 340),
                    state: s.13,
                },
                420,
            );
        }

        let mut hist = self.throughput_ring.write();
        hist.clear();
        for i in 0..CHART_POINTS {
            let wave = ((i as f64) * 0.35).sin() * 480.0 + ((i as f64) * 0.17).cos() * 240.0;
            let down = (1850.0 + wave).max(240.0);
            let up = (420.0 + wave * 0.25).max(80.0);
            hist.push_back(ThroughputPoint {
                tick_label: format!("{:02}s", i),
                up_kbps: up,
                down_kbps: down,
                direct_kbps: down * 0.32,
                proxy_kbps: down * 0.68,
            });
        }
        self.current_up_bps.store(492 * 1024, Ordering::Relaxed);
        self.current_down_bps.store(2_340 * 1024, Ordering::Relaxed);
    }

    pub fn record_connection(&self, record: ConnectionRecord, eval_ns: u64) {
        self.total_conns.fetch_add(1, Ordering::Relaxed);
        if record.state == ConnectionState::Active {
            self.active_conns.fetch_add(1, Ordering::Relaxed);
        }
        self.total_up.fetch_add(record.up_bytes, Ordering::Relaxed);
        self.total_down.fetch_add(record.down_bytes, Ordering::Relaxed);
        self.eval_ns_sum.fetch_add(eval_ns, Ordering::Relaxed);
        self.eval_count.fetch_add(1, Ordering::Relaxed);

        let entry = self
            .app_map
            .entry(record.process_name.clone())
            .or_insert_with(|| AppCounters {
                process_name: record.process_name.clone(),
                process_path: record.process_path.clone(),
                active_conns: AtomicU64::new(0),
                total_conns: AtomicU64::new(0),
                up_bytes: AtomicU64::new(0),
                down_bytes: AtomicU64::new(0),
                primary_action: RwLock::new(record.action_label.clone()),
            });
        entry.total_conns.fetch_add(1, Ordering::Relaxed);
        if record.state == ConnectionState::Active {
            entry.active_conns.fetch_add(1, Ordering::Relaxed);
        }
        entry.up_bytes.fetch_add(record.up_bytes, Ordering::Relaxed);
        entry.down_bytes.fetch_add(record.down_bytes, Ordering::Relaxed);
        *entry.primary_action.write() = record.action_label.clone();

        let mut ring = self.recent_ring.write();
        if ring.len() >= RING_CAPACITY {
            ring.pop_front();
        }
        ring.push_back(record);
    }

    pub fn push_throughput_tick(
        &self,
        tick_label: String,
        up_kbps: f64,
        down_kbps: f64,
        direct_kbps: f64,
        proxy_kbps: f64,
    ) {
        self.current_up_bps
            .store((up_kbps * 1024.0) as u64, Ordering::Relaxed);
        self.current_down_bps
            .store((down_kbps * 1024.0) as u64, Ordering::Relaxed);

        let mut hist = self.throughput_ring.write();
        if hist.len() >= CHART_POINTS {
            hist.pop_front();
        }
        hist.push_back(ThroughputPoint {
            tick_label,
            up_kbps,
            down_kbps,
            direct_kbps,
            proxy_kbps,
        });
    }

    pub fn snapshot(&self, max_conns: usize) -> TelemetrySnapshot {
        let eval_count = self.eval_count.load(Ordering::Relaxed).max(1);
        let avg_eval = self.eval_ns_sum.load(Ordering::Relaxed) / eval_count;

        let recent_connections: Vec<ConnectionRecord> = {
            let ring = self.recent_ring.read();
            ring.iter().rev().take(max_conns).cloned().collect()
        };

        let history: Vec<ThroughputPoint> = self.throughput_ring.read().iter().cloned().collect();

        let mut app_summaries: Vec<AppUsageSummary> = self
            .app_map
            .iter()
            .map(|item| {
                let c = item.value();
                AppUsageSummary {
                    process_name: c.process_name.clone(),
                    process_path: c.process_path.clone(),
                    active_conns: c.active_conns.load(Ordering::Relaxed) as u32,
                    total_conns: c.total_conns.load(Ordering::Relaxed),
                    up_bytes: c.up_bytes.load(Ordering::Relaxed),
                    down_bytes: c.down_bytes.load(Ordering::Relaxed),
                    up_bps: 0,
                    down_bps: 0,
                    primary_action: c.primary_action.read().clone(),
                }
            })
            .collect();
        app_summaries.sort_by(|a, b| (b.up_bytes + b.down_bytes).cmp(&(a.up_bytes + a.down_bytes)));

        TelemetrySnapshot {
            total_up_bytes: self.total_up.load(Ordering::Relaxed),
            total_down_bytes: self.total_down.load(Ordering::Relaxed),
            current_up_bps: self.current_up_bps.load(Ordering::Relaxed),
            current_down_bps: self.current_down_bps.load(Ordering::Relaxed),
            active_connections: self.active_conns.load(Ordering::Relaxed) as usize,
            total_connections: self.total_conns.load(Ordering::Relaxed),
            avg_rule_eval_ns: avg_eval,
            daemon_rss_kb: self.daemon_rss_kb.load(Ordering::Relaxed),
            history,
            recent_connections,
            app_summaries,
        }
    }
}

/// Formats a connection event in Proxifier-style structured log syntax.
pub fn format_proxifier_log_line(c: &ConnectionRecord) -> String {
    let proto_tag = if c.protocol == TransportProtocol::Tcp {
        String::new()
    } else {
        format!(" ({})", c.protocol.label())
    };
    let v6_tag = if c.is_ipv6 { " (IPv6)" } else { "" };
    let secs = (c.timestamp_ms / 1000) % 86400;
    let hh = (secs / 3600) % 24;
    let mm = (secs / 60) % 60;
    let ss = secs % 60;
    let life = if c.lifetime_ms < 1000 {
        "<1 sec".to_string()
    } else {
        format!("{:.1} sec", c.lifetime_ms as f64 / 1000.0)
    };
    match c.state {
        ConnectionState::Blocked => format!(
            "[{hh:02}:{mm:02}:{ss:02}] {} - {}:{}{proto_tag}{v6_tag} matching [{}] : connection blocked",
            c.process_name, c.dst_host, c.dst_port, c.rule_name
        ),
        ConnectionState::Closed => format!(
            "[{hh:02}:{mm:02}:{ss:02}] {} - {}:{}{proto_tag}{v6_tag} close, {}B sent, {}B received, lifetime {life} ({})",
            c.process_name, c.dst_host, c.dst_port, c.up_bytes, c.down_bytes, c.action_label
        ),
        ConnectionState::Active => format!(
            "[{hh:02}:{mm:02}:{ss:02}] {} - {}:{}{proto_tag}{v6_tag} open via {} [{}]",
            c.process_name, c.dst_host, c.dst_port, c.action_label, c.rule_name
        ),
        ConnectionState::Error => format!(
            "[{hh:02}:{mm:02}:{ss:02}] {} - {}:{}{proto_tag}{v6_tag} error [{}]",
            c.process_name, c.dst_host, c.dst_port, c.rule_name
        ),
    }
}
