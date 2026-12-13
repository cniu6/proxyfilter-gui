//! GPUI owns unsaved forms. UnifiedCore remains the sole owner of applied settings.
mod components;
mod controls;
mod fields;
mod gate;
mod node_draft;
mod palette;
mod rule_draft;
mod shell;
mod tokens;
mod views;

use crate::core::{CommandState, UnifiedCore};
use fields::Field;
use gate::{Frame, Gate};
use gpui_kit::*;
use node_draft::NodeDraft;
use proxyfiter_core::{
    AppConfig, EngineMode, ExportFormat, NetworkInterfaceInfo, TelemetrySnapshot,
};
use proxyfiter_engine::EngineDescriptor;
use rule_draft::RuleDraft;
use shell::NavTab;
use std::{sync::Arc, time::Duration};
use views::rules::TestFlow;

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

#[derive(Clone, PartialEq, Eq)]
enum Confirm {
    DeleteNode(String),
    DeleteRule(String),
    DiscardRule,
    Engine(views::engines::Review),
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
    gate: Gate,
    active_tab: NavTab,
    page_scrolls: shell::PageScrolls,
    compact: bool,
    snapshot: TelemetrySnapshot,
    interfaces: Option<Vec<NetworkInterfaceInfo>>,
    descriptors: Vec<EngineDescriptor>,
    proto_filter: ProtoFilter,
    rule_filter: RuleFilter,
    rule_screen: views::rules::Screen,
    rule_page: usize,
    node_page: usize,
    rule: Option<RuleDraft>,
    node: Option<NodeDraft>,
    tester: TestFlow,
    listener: Field,
    listener_failure: Option<String>,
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
                    // The snapshot itself takes a mutex. Core sampling continues independently.
                    if app.busy().is_none() {
                        app.snapshot = app.core.telemetry.snapshot(64);
                    }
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
            gate: Gate::default(),
            active_tab: NavTab::Overview,
            page_scrolls: shell::PageScrolls::default(),
            compact: false,
            interfaces: None,
            proto_filter: ProtoFilter::All,
            rule_filter: RuleFilter::All,
            rule_screen: views::rules::Screen::default(),
            rule_page: 0,
            node_page: 0,
            rule: None,
            node: None,
            tester: TestFlow::new(window, cx),
            listener: Field::new(addr, "回环地址:端口", window, cx),
            listener_failure: None,
            export_format: ExportFormat::Toml,
            pending_import: None,
            confirm: None,
            status_banner: SharedString::default(),
            failed: false,
        }
    }

    fn busy(&self) -> Option<CommandState> {
        self.gate.busy(self.core.command_state())
    }

    fn frame(&self) -> Frame {
        self.gate.frame(self.core.config_revision())
    }

    /// Check before reading a core lock or performing an external side effect.
    fn allows(&self, frame: Frame) -> bool {
        self.gate.allows(
            frame,
            self.core.command_state(),
            self.core.config_revision(),
        )
    }

    fn navigate(&mut self, next: NavTab) {
        if self.active_tab != next {
            self.gate.navigate();
            self.active_tab = next;
            // Discard picker metadata and invalidate any late enumeration.
            self.rule_screen.clear_processes();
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
        if self.busy().is_some() {
            return false;
        }
        let mut candidate = self.core.config.read().clone();
        edit(&mut candidate);
        self.apply(candidate, success)
    }

    fn apply(&mut self, cfg: AppConfig, success: &str) -> bool {
        if self.busy().is_some() {
            return false;
        }
        let result = self.core.apply_config(cfg).map(|_| ());
        if !self.report(result, success) {
            return false;
        }
        self.gate.invalidate();
        self.confirm = None;
        self.pending_import = None;
        self.tester.result = None;
        true
    }
}
