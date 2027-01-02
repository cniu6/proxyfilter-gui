//! Stable event identities. Only these codes, never an error chain, go to the journal.

use crate::{i18n::runtime as tr, journal::Journal, problem::Problem};
#[cfg(feature = "console")]
use proxyfilter_core::{MemLogCategory, MemLogLevel, MemoryLogRing};
use std::sync::{Arc, Weak};
use tracing::{span, Event, Level, Metadata, Subscriber};

pub(super) const DATA_LOCK: Problem = Problem::new(tr::data_lock, "PF1001");
pub(super) const DATA_ACCESS: Problem = Problem::new(tr::data_access, "PF1024");
pub(super) const CONFIG_READ: Problem = Problem::new(tr::config_read, "PF1002");
pub(super) const CONFIG_INVALID: Problem = Problem::new(tr::config_invalid, "PF1003");
pub(super) const CONFIG_CREATE: Problem = Problem::new(tr::config_create, "PF1005");
pub(super) const CONFIG_RESTORED: Problem = Problem::new(tr::config_restored, "PF1006");
pub(super) const LEFTOVERS_CLEARED: Problem = Problem::new(tr::leftovers_cleared, "PF1007");
pub(super) const SYSTEM_PROXY_RECOVERED: Problem =
    Problem::new(tr::system_proxy_recovered, "PF1036");
pub(super) const ENGINE_UNKNOWN: Problem = Problem::new(tr::engine_unknown, "PF1010");
pub(super) const RUNTIME_START: Problem = Problem::new(tr::runtime_start, "PF1011");
pub(super) const CLOSING: Problem = Problem::new(tr::stopping, "PF1012");
pub(super) const BUSY: Problem = Problem::new(tr::busy, "PF1013");
pub(super) const STALE: Problem = Problem::new(tr::stale, "PF1014");
pub(super) const TASK_STOPPED: Problem = Problem::new(tr::task_stopped, "PF1015");
pub(super) const RESERVE: Problem = Problem::new(tr::reserve, "PF1016");
pub(super) const SAVE: Problem = Problem::new(tr::save, "PF1017");
pub(super) const ACTIVATE: Problem = Problem::new(tr::activate, "PF1018");
pub(super) const RESTART: Problem = Problem::new(tr::restart, "PF1019");
pub(super) const ROLLBACK: Problem = Problem::new(tr::rollback, "PF1020");
pub(super) const CLEANUP: Problem = Problem::new(tr::cleanup, "PF1021");
pub(super) const START: Problem = Problem::new(tr::start, "PF1022");
pub(super) const ENGINE_START: Problem = Problem::new(tr::engine_start, "PF1037");
pub(super) const DRIVER_UNSIGNED: Problem = Problem::new(tr::driver_unsigned, "PF1054");
pub(super) const DRIVER_BLOCKED: Problem = Problem::new(tr::driver_blocked, "PF1055");
pub(super) const STACK_PORT: Problem = Problem::new(tr::stack_port, "PF1038");
pub(super) const STACK_GUARD: Problem = Problem::new(tr::stack_guard, "PF1039");
pub(super) const STRICT_NEEDS_ADMIN: Problem = Problem::new(tr::strict_needs_admin, "PF1050");
pub(super) const STRICT_FAILED: Problem = Problem::new(tr::strict_failed, "PF1051");
pub(super) const MODE_START: Problem = Problem::new(tr::mode_start, "PF1052");
pub(super) const STACK_CHANGE: Problem = Problem::new(tr::stack_change, "PF1053");
pub(super) const STOP: Problem = Problem::new(tr::stop, "PF1023");
pub(super) const UNSUPPORTED: Problem = Problem::new(tr::unsupported, "PF1026");
pub(super) const LISTENER_STOPPED: Problem = Problem::new(tr::listener_stopped, "PF1029");
pub(super) const SIGNAL: Problem = Problem::new(tr::signal_error, "PF1030");
#[cfg(any(feature = "desktop", feature = "web-shell"))]
pub(crate) const GUI_CRASHED: Problem = Problem::new(tr::gui_crashed, "PF1115");
#[cfg(feature = "desktop")]
pub(crate) const GUI_HUNG: Problem = Problem::new(tr::gui_hung, "PF1116");
pub(super) const PROFILE_SYNC: Problem = Problem::new(tr::profile_sync, "PF1031");
pub(super) const PROFILE_ACTIVE: Problem = Problem::new(tr::profile_active, "PF1032");
pub(super) const PROFILE_BACKUP: Problem = Problem::new(tr::profile_backup, "PF1033");
pub(super) const PROFILE_LIMIT: Problem = Problem::new(tr::profile_limit, "PF1034");
pub(super) const PROFILE_CLEANUP: Problem = Problem::new(tr::profile_cleanup, "PF1035");
pub(super) const PREFS_WARNING: Problem = Problem::new(tr::prefs_warning, "PF2001");
pub(super) const PREFS_SAVE: Problem = Problem::new(tr::prefs_save, "PF2002");
pub(super) const PREFS_CLEANUP: Problem = Problem::new(tr::prefs_cleanup, "PF2003");
pub(super) const LOGS_CLEAR: Problem = Problem::new(tr::logs_clear, "PF2004");
pub(super) const LOGS_UNAVAILABLE: Problem = Problem::new(tr::logs_unavailable, "PF2005");

impl super::UnifiedCore {
    /// Whether a notice about the last run's cleanup is showing.
    pub fn has_recovery_notice(&self) -> bool {
        !self.recovery.lock().is_empty()
    }

    /// Hide the notices about the last run's cleanup; they report something
    /// already fixed, so they need no action and should not stay on every page.
    pub fn dismiss_recovery_notice(&self) {
        self.recovery.lock().clear();
    }

    /// Render current diagnostics at read time so changing languages never leaves stale text.
    pub fn diagnostic(&self) -> Option<String> {
        let unavailable =
            self.command_state() != super::CommandState::Closing && !self.journal().available();
        let messages: Vec<_> = self
            .recovery
            .lock()
            .clone()
            .into_iter()
            .chain(*self.lifecycle.engine_error.read())
            .chain(self.engine_fault())
            .chain(self.lifecycle.companions.problem())
            .chain(
                self.lifecycle
                    .ports
                    .degraded()
                    .then_some(Problem::new(crate::i18n::problem::port_startup, "PF3089")),
            )
            .chain(*self.lifecycle.profile_sync_error.read())
            .chain(
                self.lifecycle
                    .rule_data_missing
                    .load(std::sync::atomic::Ordering::Relaxed)
                    .then_some(Problem::new(
                        crate::i18n::problem::rule_data_missing,
                        "PF3096",
                    )),
            )
            .chain(self.settings.warning())
            .chain(unavailable.then_some(LOGS_UNAVAILABLE))
            .map(|problem| format!("{problem} · {}", problem.code()))
            .collect();
        (!messages.is_empty()).then(|| messages.join(" · "))
    }
}

/// Preserve precise typed validation failures while providing safe context for unknowns.
pub(super) fn classify(error: anyhow::Error, fallback: Problem) -> anyhow::Error {
    let problem = Problem::from_error(&error).or(fallback);
    error.context(problem)
}

/// A check the user asked for that failed: the live log only, not the disk.
#[cfg(feature = "console")]
pub(super) fn check_failed(log: &MemoryLogRing, problem: Problem) {
    let (level, category) = (MemLogLevel::Warn, MemLogCategory::Error);
    log.push_once(level, category, problem.code(), problem.text());
}

/// The Windows error code inside an engine error, such as `0x80320009`. It
/// says why without repeating any rule, address or program from the settings.
#[cfg(feature = "console")]
pub(super) fn os_code(error: &anyhow::Error) -> Option<String> {
    if let Some(refused) = error.downcast_ref::<proxyfilter_engine::driver_policy::DriverRefused>()
    {
        return Some(format!("Win32 {}", refused.code));
    }
    if let Some(open_err) =
        error.downcast_ref::<proxyfilter_engine::driver_policy::DriverOpenError>()
    {
        return Some(format!("Win32 {}", open_err.code));
    }
    let text = format!("{error:#}");
    let code = text.split_once("code 0x")?.1.get(..8)?;
    code.bytes()
        .all(|c| c.is_ascii_hexdigit())
        .then(|| format!("0x{code}"))
}

/// Put a failed change's event and Windows code in the live log.
#[cfg(feature = "console")]
pub(super) fn change_failed(log: &MemoryLogRing, error: &anyhow::Error) {
    if let Some(code) = os_code(error) {
        let event = Problem::from_error(error).code();
        let (level, category) = (MemLogLevel::Warn, MemLogCategory::Error);
        log.push_once(level, category, event, &code);
    }
}

pub(super) fn record(journal: &Journal, error: &anyhow::Error) {
    journal.report(Problem::from_error(error));
}

// Engine tracing contains addresses and raw IO errors. Never visit fields or use a
// formatting subscriber. Filter even when embedded crates emit unrelated events.
struct EngineEvents(Weak<Journal>);

impl Subscriber for EngineEvents {
    fn enabled(&self, meta: &Metadata<'_>) -> bool {
        meta.target().starts_with("proxyfilter_engine::") && *meta.level() <= Level::WARN
    }

    fn new_span(&self, _span: &span::Attributes<'_>) -> span::Id {
        span::Id::from_u64(1)
    }

    fn record(&self, _span: &span::Id, _values: &span::Record<'_>) {}

    fn record_follows_from(&self, _span: &span::Id, _follows: &span::Id) {}

    fn event(&self, event: &Event<'_>) {
        if !self.enabled(event.metadata()) {
            return;
        }
        if let Some(journal) = self.0.upgrade() {
            journal.record(if *event.metadata().level() == Level::ERROR {
                "PF1009"
            } else {
                "PF1008"
            });
        }
    }

    fn enter(&self, _span: &span::Id) {}

    fn exit(&self, _span: &span::Id) {}
}

/// Process-wide hooks are explicitly installed by the application, never test fixtures.
pub(super) fn install(journal: &Arc<Journal>) {
    journal.install_panic_hook();
    let _ = tracing::subscriber::set_global_default(EngineEvents(Arc::downgrade(journal)));
}
