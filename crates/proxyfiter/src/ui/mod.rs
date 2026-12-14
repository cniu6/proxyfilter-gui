//! GPUI owns unsaved forms. UnifiedCore remains the sole owner of applied settings.
mod components;
mod controls;
mod fields;
mod gate;
mod node_draft;
mod palette;
mod prefs;
mod profiles_cache;
mod rule_draft;
mod shell;
mod tokens;
mod views;
mod widgets;

use crate::core::{CommandState, UnifiedCore};
use crate::{i18n::common, problem::Problem};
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
    Disabled,
}

#[derive(Clone, PartialEq, Eq)]
enum Confirm {
    DeleteNode(String),
    DeleteRule(String),
    DeleteProfile(String),
    DiscardRule,
    Stop,
    Engine(views::engines::Review),
}

fn mode_label(mode: EngineMode) -> &'static str {
    if mode == EngineMode::SystemProxyPac {
        common::manual_pac()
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
    listener_failure: Option<Problem>,
    export_format: ExportFormat,
    pending_import: Option<AppConfig>,
    confirm: Option<Confirm>,
    status_banner: SharedString,
    failed: bool,
    preferences_pending: bool,
    clear_pending: bool,
    clear_logs_confirmed: bool,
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
                    // The snapshot itself takes a mutex. Core sampling continues independently.
                    if app.busy().is_none() {
                        app.snapshot = app.core.telemetry.snapshot(64);
                        app.profiles_cache.poll(&app.core, cx);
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
            rule_screen: {
                let mut screen = views::rules::Screen::new(window, cx);
                screen.style = ui_prefs.rule_style;
                screen
            },
            profiles_cache: profiles_cache::ProfilesCache::default(),
            profile_page: 0,
            profile_form: None,
            profile_export: None,
            profile_name: Field::new("", common::profile_placeholder, window, cx),
            import_name: Field::new("", common::profile_placeholder, window, cx),
            rule_page: 0,
            node_page: 0,
            rule: None,
            node: None,
            tester: TestFlow::new(window, cx),
            listener: Field::new(addr, common::listener_placeholder, window, cx),
            listener_failure: None,
            export_format: ExportFormat::Toml,
            pending_import: None,
            confirm: None,
            status_banner: SharedString::default(),
            failed: false,
            preferences_pending: false,
            clear_pending: false,
            clear_logs_confirmed: false,
        }
    }

    fn busy(&self) -> Option<CommandState> {
        let state = self.core.command_state();
        if state == CommandState::Closing {
            return Some(state);
        }
        if self.preferences_pending || self.clear_pending {
            return Some(CommandState::Applying);
        }
        self.gate.busy(state)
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
            self.rule_screen.clear_pickers();
            self.interfaces = None;
            self.confirm = None;
            self.pending_import = None;
            self.clear_logs_confirmed = false;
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

    fn error(&mut self, text: impl Into<SharedString>) {
        self.status_banner = crate::i18n::shell::operation_failed(text.into()).into();
        self.failed = true;
    }

    fn problem(&mut self, err: &anyhow::Error) {
        let problem = Problem::from_error(err);
        self.core.journal().record(problem.code());
        self.error(format!("{problem} · {}", problem.code()));
    }

    fn activate_language(
        &mut self,
        language: proxyfiter_core::Language,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        crate::i18n::activate(language);
        if let Some(rule) = &self.rule {
            rule.refresh_language(window, cx);
        }
        if let Some(node) = &self.node {
            node.refresh_language(window, cx);
        }
        self.tester.refresh_language(window, cx);
        self.listener.refresh(window, cx);
        self.profile_name.refresh(window, cx);
        self.import_name.refresh(window, cx);
        cx.refresh_windows();
    }

    fn clear_logs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.clear_pending || self.busy().is_some() {
            return;
        }
        self.clear_pending = true;
        self.clear_logs_confirmed = false;
        self.gate.invalidate();
        let core = Arc::clone(&self.core);
        let task = cx
            .background_executor()
            .spawn(async move { core.clear_logs() });
        cx.spawn_in(window, async move |weak, cx| {
            let result = task.await;
            let _ = weak.update_in(cx, |app, _window, cx| {
                app.clear_pending = false;
                match result {
                    Ok(()) => {
                        app.status_banner = SharedString::default();
                        app.failed = false;
                        app.message(crate::i18n::settings::cleared());
                    }
                    Err(err) => app.problem(&err),
                }
                cx.refresh_windows();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn save_preferences(
        &mut self,
        preferences: proxyfiter_core::Preferences,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.preferences_pending || self.busy().is_some() {
            return;
        }
        let previous = self.core.preferences();
        if preferences == previous {
            if preferences.language == proxyfiter_core::Language::System
                && self.active_tab == NavTab::Settings
            {
                self.activate_language(preferences.language, window, cx);
            }
            return;
        }
        self.preferences_pending = true;
        self.clear_logs_confirmed = false;
        self.gate.invalidate();
        let core = Arc::clone(&self.core);
        let task = cx
            .background_executor()
            .spawn(async move { core.save_preferences(preferences) });
        cx.spawn_in(window, async move |weak, cx| {
            let result = task.await;
            let _ = weak.update_in(cx, |app, window, cx| {
                app.preferences_pending = false;
                match result {
                    Ok(()) => {
                        app.status_banner = SharedString::default();
                        app.failed = false;
                        app.activate_language(preferences.language, window, cx);
                        app.message(crate::i18n::settings::saved());
                    }
                    Err(err) => app.problem(&err),
                }
                cx.refresh_windows();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn report(&mut self, result: anyhow::Result<()>, success: &str) -> bool {
        match result {
            Ok(()) => {
                self.message(success.to_owned());
                true
            }
            Err(err) => {
                self.problem(&err);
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

    /// Like `change_config`, but the edit may fail with a localized reason
    /// (e.g. reordering an unknown rule id); nothing is applied on failure.
    fn try_config(
        &mut self,
        success: &str,
        edit: impl FnOnce(&mut AppConfig) -> anyhow::Result<()>,
    ) -> bool {
        if self.busy().is_some() {
            return false;
        }
        let mut candidate = self.core.config.read().clone();
        if let Err(error) = edit(&mut candidate) {
            self.problem(&error);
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
        if prefs.save(&self.core.data_dir).is_err() {
            self.message(common::style_not_saved());
        }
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
