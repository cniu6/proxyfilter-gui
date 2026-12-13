//! GPUI owns unsaved forms. UnifiedCore remains the sole owner of applied settings.
mod components;
mod controls;
mod fields;
mod node_draft;
mod palette;
mod rule_draft;
mod shell;
mod tokens;
mod views;

use crate::core::UnifiedCore;
use fields::Field;
use gpui_kit::*;
use node_draft::NodeDraft;
use proxyfiter_core::{
    AppConfig, EngineMode, ExportFormat, NetworkInterfaceInfo, TelemetrySnapshot,
};
use proxyfiter_engine::{EngineDescriptor, RunningProcessInfo};
use rule_draft::{RuleDraft, TestFlow};
use shell::NavTab;
use std::{sync::Arc, time::Duration};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProtoFilter {
    All,
    Tcp,
    Udp,
    Quic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RuleFilter {
    All,
    Proxy,
    Direct,
    DirectNic,
    Block,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Confirm {
    DeleteNode(String),
    DeleteRule(String),
    DiscardRule,
    Stop,
    Rebind(String),
    EnablePac,
}

fn mode_label(mode: EngineMode) -> &'static str {
    if mode == EngineMode::SystemProxyPac {
        "手动 PAC"
    } else {
        mode.short_name()
    }
}

/// Window-local drafts survive sampling, resizing, navigation and failed saves.
pub struct ProxyFiterApp {
    core: Arc<UnifiedCore>,
    active_tab: NavTab,
    page_scrolls: shell::PageScrolls,
    compact: bool,
    snapshot: TelemetrySnapshot,
    interfaces: Option<Vec<NetworkInterfaceInfo>>,
    processes: Vec<RunningProcessInfo>,
    descriptors: Vec<EngineDescriptor>,
    proto_filter: ProtoFilter,
    rule_filter: RuleFilter,
    rule_screen: views::rules::Screen,
    rule_page: usize,
    node_page: usize,
    process_page: usize,
    rule: Option<RuleDraft>,
    node: Option<NodeDraft>,
    tester: TestFlow,
    listener: Field,
    export_format: ExportFormat,
    pending_import: Option<AppConfig>,
    confirm: Option<Confirm>,
    status_banner: SharedString,
    failed: bool,
}

impl ProxyFiterApp {
    /// Build the persistent input entities on the window's foreground thread.
    pub fn new(core: Arc<UnifiedCore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        palette::apply(cx);
        let addr = core.config.read().mixed_listen_addr.clone();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            if this
                .update(cx, |app, cx| {
                    app.snapshot = app.core.telemetry.snapshot(64);
                    cx.notify();
                })
                .is_err()
            {
                break;
            }
        })
        .detach();
        Self {
            snapshot: core.telemetry.snapshot(64),
            descriptors: core.engine_descriptors(),
            core,
            active_tab: NavTab::Overview,
            page_scrolls: shell::PageScrolls::default(),
            compact: false,
            interfaces: None,
            processes: Vec::new(),
            proto_filter: ProtoFilter::All,
            rule_filter: RuleFilter::All,
            rule_screen: views::rules::Screen::default(),
            rule_page: 0,
            node_page: 0,
            process_page: 0,
            rule: None,
            node: None,
            tester: TestFlow::new(window, cx),
            listener: Field::new(addr, "回环地址:端口", window, cx),
            export_format: ExportFormat::Toml,
            pending_import: None,
            confirm: None,
            status_banner: SharedString::default(),
            failed: false,
        }
    }

    fn navigate(&mut self, next: NavTab) {
        if self.active_tab != next {
            self.active_tab = next;
            // Never carry displayed adapter names and addresses across pages.
            self.interfaces = None;
            self.confirm = None;
            self.pending_import = None;
            self.status_banner = SharedString::default();
            self.failed = false;
        }
    }

    fn message(&mut self, text: impl Into<SharedString>) {
        self.status_banner = text.into();
        self.failed = false;
    }

    fn error(&mut self, error: impl std::fmt::Display) {
        self.status_banner = format!("操作失败：{error}").into();
        self.failed = true;
    }

    fn report(&mut self, result: anyhow::Result<()>, success: &str) -> bool {
        match result {
            Ok(()) => {
                self.message(success.to_owned());
                true
            }
            Err(err) => {
                self.error(err);
                false
            }
        }
    }

    // Release the read guard before acquiring the runtime's configuration transaction.
    fn change_config(&mut self, success: &str, edit: impl FnOnce(&mut AppConfig)) -> bool {
        let mut candidate = self.core.config.read().clone();
        edit(&mut candidate);
        self.apply(candidate, success)
    }

    fn apply(&mut self, cfg: AppConfig, success: &str) -> bool {
        let result = self.core.apply_config(cfg).map(|_| ());
        if !self.report(result, success) {
            return false;
        }
        self.confirm = None;
        self.pending_import = None;
        self.tester.result = None;
        true
    }
}
