pub mod components;
mod shell;
pub mod tokens;
pub mod views;
use shell::NavTab;

use crate::core::UnifiedCore;
use gpui_kit::*;
use proxyfiter_core::{
    export_config_string, export_config_to_dir, import_config_from_str, DnsResolutionMode,
    EngineMode, ExportFormat, NetworkInterfaceInfo, NicBindingPolicy, RoutingRule, RuleAction,
    TelemetrySnapshot, TransportProtocol,
};
use proxyfiter_engine::{
    list_running_processes, list_system_interfaces, EngineDescriptor, RunningProcessInfo,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtoFilter {
    All,
    Tcp,
    Udp,
    Quic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleFilter {
    All,
    Proxy,
    DirectNic,
    Block,
}

/// Owns the live session and the current page state.
pub struct ProxyFiterApp {
    compact: bool,
    pub core: Arc<UnifiedCore>,
    active_tab: NavTab,
    pub snapshot: TelemetrySnapshot,
    pub interfaces: Vec<NetworkInterfaceInfo>,
    pub processes: Vec<RunningProcessInfo>,
    pub descriptors: Vec<EngineDescriptor>,
    pub proto_filter: ProtoFilter,
    pub rule_filter: RuleFilter,
    pub export_format: ExportFormat,
    pub export_preview: String,
    pub last_export_path: Option<PathBuf>,
    pub last_apply_ms: f64,
    pub tick_counter: u64,
    pub status_banner: SharedString,
}

impl ProxyFiterApp {
    pub fn new(core: Arc<UnifiedCore>, cx: &mut Context<Self>) -> Self {
        let snapshot = core.telemetry.snapshot(64);
        let interfaces = list_system_interfaces();
        let processes = list_running_processes();
        let descriptors = core.engine_descriptors();
        let export_preview =
            export_config_string(&core.config.read(), ExportFormat::Toml).unwrap_or_default();

        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let res = this.update(cx, |app, cx| {
                app.tick_counter += 1;
                app.snapshot = app.core.telemetry.snapshot(64);
                cx.notify();
            });
            if res.is_err() {
                break;
            }
        })
        .detach();

        Self {
            core,
            active_tab: NavTab::Overview,
            snapshot,
            interfaces,
            processes,
            descriptors,
            proto_filter: ProtoFilter::All,
            rule_filter: RuleFilter::All,
            export_format: ExportFormat::Toml,
            export_preview,
            last_export_path: None,
            last_apply_ms: 0.0,
            compact: false,
            tick_counter: 0,
            status_banner: SharedString::default(),
        }
    }

    pub fn refresh_export_preview(&mut self) {
        let cfg = self.core.config.read();
        self.export_preview = export_config_string(&cfg, self.export_format)
            .unwrap_or_else(|e| format!("生成失败: {e}"));
    }

    pub fn hot_reload_now(&mut self, msg: impl Into<String>) {
        let start = Instant::now();
        let ver = self.core.hot_reload_all();
        self.last_apply_ms = start.elapsed().as_secs_f64() * 1000.0;
        self.refresh_export_preview();
        self.status_banner = format!(
            "{} (v{ver} · 耗时 {:.2} ms)",
            msg.into(),
            self.last_apply_ms
        )
        .into();
    }

    pub fn toggle_rule(&mut self, rule_id: &str, enabled: bool) {
        let name = {
            let mut cfg = self.core.config.write();
            cfg.rules.iter_mut().find(|r| r.id == rule_id).map(|r| {
                r.enabled = enabled;
                r.name.clone()
            })
        };
        if let Some(name) = name {
            self.hot_reload_now(format!(
                "已{}规则「{name}」",
                if enabled { "启用" } else { "停用" }
            ));
        }
    }

    pub fn bump_rule_priority(&mut self, rule_id: &str, delta: i32) {
        let found = {
            let mut cfg = self.core.config.write();
            let mut info = None;
            if let Some(r) = cfg.rules.iter_mut().find(|r| r.id == rule_id) {
                r.priority = (r.priority + delta).clamp(1, 9999);
                info = Some((r.name.clone(), r.priority));
            }
            cfg.rules.sort_by_key(|r| std::cmp::Reverse(r.priority));
            info
        };
        if let Some((name, prio)) = found {
            self.hot_reload_now(format!("调整规则「{name}」优先级至 P{prio}"));
        }
    }

    pub fn cycle_rule_action(&mut self, rule_id: &str) {
        let msg = {
            let mut cfg = self.core.config.write();
            let first_proxy = cfg
                .proxies
                .first()
                .map(|p| p.id.clone())
                .unwrap_or_else(|| "hk-socks5".to_string());
            let first_nic = self
                .interfaces
                .first()
                .map(|n| n.id.clone())
                .unwrap_or_else(|| "nic-eth0".to_string());
            cfg.rules.iter_mut().find(|r| r.id == rule_id).map(|r| {
                r.action = match &r.action {
                    RuleAction::Proxy(_) | RuleAction::AdaptiveGroup { .. } => RuleAction::Direct,
                    RuleAction::Direct => RuleAction::DirectNic(first_nic),
                    RuleAction::DirectNic(_) => RuleAction::Block,
                    RuleAction::Block => RuleAction::Proxy(first_proxy),
                };
                format!("已切换「{}」动作为：{}", r.name, r.action.summary())
            })
        };
        if let Some(m) = msg {
            self.hot_reload_now(m);
        }
    }

    pub fn delete_rule(&mut self, rule_id: &str) {
        let removed = {
            let mut cfg = self.core.config.write();
            let before = cfg.rules.len();
            cfg.rules.retain(|r| r.id != rule_id);
            cfg.rules.len() < before
        };
        if removed {
            self.hot_reload_now("已删除分流规则并重建无锁索引");
        }
    }

    pub fn add_rule_for_process(&mut self, proc_name: &str, direct_nic: bool) {
        let first_nic = self
            .interfaces
            .first()
            .map(|n| n.id.clone())
            .unwrap_or_else(|| "nic-eth0".to_string());
        let first_proxy = self
            .core
            .config
            .read()
            .proxies
            .first()
            .map(|p| p.id.clone())
            .unwrap_or_else(|| "hk-socks5".to_string());
        let idx = {
            let mut cfg = self.core.config.write();
            let idx = cfg.rules.len() + 1;
            let action = if direct_nic {
                RuleAction::DirectNic(first_nic)
            } else {
                RuleAction::Proxy(first_proxy)
            };
            let preferred_engine = if direct_nic {
                Some(EngineMode::DirectNic)
            } else {
                Some(cfg.active_engine)
            };
            cfg.rules.insert(
                0,
                RoutingRule {
                    id: format!("rule-proc-{idx}"),
                    name: format!(
                        "{proc_name} — {}",
                        if direct_nic {
                            "指定网卡直连(预留)"
                        } else {
                            "进程分流代理"
                        }
                    ),
                    enabled: true,
                    priority: 910,
                    processes: vec![proc_name.to_string()],
                    domains: vec![],
                    cidrs: vec![],
                    ports: vec![],
                    protocol: TransportProtocol::Any,
                    preferred_engine,
                    action,
                    anti_cheat_safe: direct_nic,
                    hit_count: 0,
                },
            );
            idx
        };
        self.hot_reload_now(format!("已为进程 {proc_name} 创建规则 #{idx}"));
    }

    pub fn add_quick_rule(&mut self) {
        let idx = {
            let mut cfg = self.core.config.write();
            let idx = cfg.rules.len() + 1;
            let engine = cfg.active_engine;
            cfg.rules.insert(
                0,
                RoutingRule {
                    id: format!("rule-custom-{idx}"),
                    name: format!("自定义高速分流规则 #{idx} (AI/API)"),
                    enabled: true,
                    priority: 820,
                    processes: vec!["cursor.exe".to_string(), "code.exe".to_string()],
                    domains: vec![".openai.com".to_string(), ".anthropic.com".to_string()],
                    cidrs: vec![],
                    ports: vec!["443".to_string()],
                    protocol: TransportProtocol::Any,
                    preferred_engine: Some(engine),
                    action: RuleAction::AdaptiveGroup {
                        candidates: vec!["hk-socks5".to_string(), "jp-https".to_string()],
                        fallback_direct: false,
                        max_latency_ms: 180,
                    },
                    anti_cheat_safe: true,
                    hit_count: 0,
                },
            );
            idx
        };
        self.hot_reload_now(format!("新增规则 #{idx} 并完成无锁索引重建"));
    }

    pub fn switch_engine(&mut self, mode: EngineMode) {
        let start = Instant::now();
        if let Err(err) = self.core.switch_engine(mode) {
            self.status_banner = format!("切换引擎失败: {err}").into();
            return;
        }
        self.last_apply_ms = start.elapsed().as_secs_f64() * 1000.0;
        self.refresh_export_preview();
        let stage = self.core.active_engine.read().stage();
        self.status_banner = format!(
            "已切换核心引擎至：{} [{}] (耗时 {:.2} ms)",
            mode.label(),
            stage.label(),
            self.last_apply_ms
        )
        .into();
    }

    pub fn toggle_nic_binding(&mut self, id: &str, enabled: bool) {
        let proc_name = {
            let mut cfg = self.core.config.write();
            cfg.nic_bindings.iter_mut().find(|b| b.id == id).map(|b| {
                b.enabled = enabled;
                b.process_pattern.clone()
            })
        };
        if let Some(proc_name) = proc_name {
            let _ = self.core.persistence.save_config(&self.core.config.read());
            self.refresh_export_preview();
            self.status_banner = format!(
                "{}进程「{proc_name}」物理网卡策略（内核路由写表待 Phase 3 接入）",
                if enabled { "启用" } else { "暂停" }
            )
            .into();
        }
    }

    pub fn bind_sample_nic(&mut self, nic_id: &str, nic_name: &str) {
        let policy = NicBindingPolicy {
            id: format!("bind-{nic_id}"),
            process_pattern: "steam.exe / download*.exe".to_string(),
            target_nic_id: nic_id.to_string(),
            target_nic_name: nic_name.to_string(),
            zero_drop_on_exit: true,
            active_pid_count: 2,
            enabled: true,
        };
        {
            let mut cfg = self.core.config.write();
            if let Some(existing) = cfg.nic_bindings.iter_mut().find(|p| p.id == policy.id) {
                existing.enabled = true;
            } else {
                cfg.nic_bindings.push(policy);
            }
            let _ = self.core.persistence.save_config(&cfg);
        }
        self.refresh_export_preview();
        self.status_banner =
            format!("已保存 DirectNIC 策略「{nic_name}」（配置已落盘，内核路由执行待 Phase 3）")
                .into();
    }

    pub fn ping_all_proxies(&mut self) {
        {
            let mut cfg = self.core.config.write();
            for (i, p) in cfg.proxies.iter_mut().enumerate() {
                let jitter = ((self.tick_counter + i as u64 * 7) % 15) as u32;
                p.latency_ms = Some(22 + (i as u32 * 24) + jitter);
                p.healthy = true;
            }
        }
        self.hot_reload_now("已刷新节点模拟探测延迟与权重（真实主动探针待 Phase 4）");
    }

    pub fn refresh_interfaces(&mut self) {
        self.interfaces = list_system_interfaces();
        self.status_banner = format!(
            "已刷新本机网络适配器，共检测到 {} 个接口",
            self.interfaces.len()
        )
        .into();
    }

    pub fn refresh_processes(&mut self) {
        self.processes = list_running_processes();
        let cores = self.processes.iter().filter(|p| p.is_proxy_core).count();
        self.status_banner = format!(
            "已扫描本机运行进程 {} 个（检测到 {} 个上游代理内核自动免疫防环）",
            self.processes.len(),
            cores
        )
        .into();
    }

    pub fn set_dns_mode(&mut self, mode: DnsResolutionMode) {
        {
            let mut cfg = self.core.config.write();
            cfg.dns_and_leak.dns_mode = mode;
        }
        self.hot_reload_now(format!("已切换 DNS 解析模式：{}", mode.label()));
    }

    pub fn export_to_disk(&mut self) {
        let export_dir = self.core.data_dir.join("exports");
        let res = {
            let cfg = self.core.config.read();
            export_config_to_dir(&cfg, &export_dir, self.export_format)
        };
        match res {
            Ok(path) => {
                self.status_banner = format!("已导出配置至：{}", path.display()).into();
                self.last_export_path = Some(path);
            }
            Err(err) => {
                self.status_banner = format!("导出配置失败: {err}").into();
            }
        }
    }

    pub fn import_from_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            self.status_banner = "剪贴板为空，请先复制 TOML / JSON / .ppx XML 配置文本".into();
            return;
        };
        let detected = if text.trim_start().starts_with('{') {
            ExportFormat::Json
        } else if text.contains("<ProxifierProfile") {
            ExportFormat::ProxifierPpx
        } else {
            ExportFormat::Toml
        };
        match import_config_from_str(&text, detected) {
            Ok(mut new_cfg) => {
                new_cfg.migrate_if_needed();
                let rule_cnt = new_cfg.rules.len();
                let proxy_cnt = new_cfg.proxies.len();
                *self.core.config.write() = new_cfg;
                self.export_format = detected;
                self.hot_reload_now(format!(
                    "已从剪贴板导入 {} 配置 ({rule_cnt} 规则 / {proxy_cnt} 节点)",
                    detected.label()
                ));
            }
            Err(err) => {
                self.status_banner = format!("剪贴板导入失败: {err}").into();
            }
        }
    }
}
