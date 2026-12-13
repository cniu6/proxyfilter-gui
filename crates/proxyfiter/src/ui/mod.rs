//! GPUI owns unsaved forms. UnifiedCore remains the sole owner of applied settings.
mod components;
mod controls;
mod fields;
mod node_draft;
mod palette;
mod prefs;
mod profiles_cache;
mod rule_draft;
mod shell;
mod tokens;
mod views;
mod widgets;

use crate::core::UnifiedCore;
use fields::Field;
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
    Disabled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Confirm {
    DeleteNode(String),
    DeleteRule(String),
    DeleteProfile(String),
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
    descriptors: Vec<EngineDescriptor>,
    proto_filter: ProtoFilter,
    rule_filter: RuleFilter,
    rule_screen: views::rules::Screen,
    profiles_cache: profiles_cache::ProfilesCache,
    profile_page: usize,
    profile_form: Option<views::profiles::ProfileForm>,
    profile_export: Option<views::profiles::ProfileExport>,
    profile_name: Field,
    import_name: Field,
    rule_page: usize,
    node_page: usize,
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
        let ui_prefs = prefs::UiPrefs::load(&core.data_dir);
        let addr = core.config.read().mixed_listen_addr.clone();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            if this
                .update(cx, |app, cx| {
                    app.snapshot = app.core.telemetry.snapshot(64);
                    app.profiles_cache.poll(&app.core, cx);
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
            proto_filter: ProtoFilter::All,
            rule_filter: RuleFilter::All,
            rule_screen: {
                let mut screen = views::rules::Screen::new(window, cx);
                screen.style = ui_prefs.rule_style;
                screen
            },
            profiles_cache: profiles_cache::ProfilesCache::default(),
            profile_page: 0,
            profile_form: None,
            profile_export: None,
            profile_name: Field::new("", "档案名称", window, cx),
            import_name: Field::new("", "档案名称", window, cx),
            rule_page: 0,
            node_page: 0,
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
            // Discard picker metadata and invalidate any late enumeration.
            self.rule_screen.clear_pickers();
            self.interfaces = None;
            self.confirm = None;
            self.pending_import = None;
            // Inline profile forms and the row export picker never survive a
            // page change; entering the page forces a fresh cache read.
            self.profile_form = None;
            self.profile_export = None;
            if next == NavTab::Profiles {
                self.profiles_cache.invalidate();
            }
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

    /// Like `change_config`, but the edit may fail with a localized reason
    /// (e.g. reordering an unknown rule id); nothing is applied on failure.
    fn try_config(
        &mut self,
        success: &str,
        edit: impl FnOnce(&mut AppConfig) -> anyhow::Result<()>,
    ) -> bool {
        let mut candidate = self.core.config.read().clone();
        if let Err(error) = edit(&mut candidate) {
            self.error(error);
            return false;
        }
        self.apply(candidate, success)
    }

    /// Persist the rules-page style preference; failures only surface as a
    /// status message and never roll back the in-memory choice.
    pub(in crate::ui) fn set_rule_style(&mut self, style: views::rules::RuleStyle) {
        if self.rule_screen.style == style {
            return;
        }
        self.rule_screen.style = style;
        let prefs = prefs::UiPrefs { rule_style: style };
        if let Err(error) = prefs.save(&self.core.data_dir) {
            self.message(format!("界面偏好未能保存：{error}"));
        }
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
