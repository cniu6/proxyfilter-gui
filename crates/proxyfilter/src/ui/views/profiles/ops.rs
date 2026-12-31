//! Shared profile mutations and the inline name form for the quick bar and
//! the profiles page. Every successful write invalidates the shared cache
//! and refetches immediately instead of waiting for the next throttled tick.
use super::model::{self, FormKind, ProfileForm};
use crate::core::UnifiedCore;
use crate::i18n::profiles as tr;
use crate::i18n::profiles::form::issue_text;
use crate::i18n::profiles::ops::{switch_blocker_text, switched_text};
use crate::ui::ProxyFilterApp;
use gpui_kit::*;
use proxyfilter_core::AppConfig;

/// Invalidate the shared cache and refetch immediately (manual 刷新/重试).
pub(in crate::ui) fn refresh(app: &mut ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) {
    app.profiles_cache.invalidate();
    let core = app.core.clone();
    app.profiles_cache.poll(&core, cx);
}

/// Open the single inline name form, pre-filling `default`. Any previously
/// open form is replaced; callers pass an already collision-free default.
pub(in crate::ui) fn open_form(
    app: &mut ProxyFilterApp,
    kind: FormKind,
    default: impl Into<String>,
    window: &mut Window,
    cx: &mut App,
) {
    app.profile_name
        .entity()
        .update(cx, |state, cx| state.set_value(default.into(), window, cx));
    app.profile_form = Some(ProfileForm { kind, error: None });
}

fn spawn_profile_op<T: Send + 'static>(
    app: &mut ProxyFilterApp,
    _window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
    work: impl FnOnce(&UnifiedCore) -> anyhow::Result<T> + Send + 'static,
    on_ok: impl FnOnce(&mut ProxyFilterApp, T, &mut Context<ProxyFilterApp>) + 'static,
) {
    let frame = app.frame();
    if app.profiles_pending || !app.allows(frame) {
        return;
    }
    app.profiles_pending = true;
    app.gate.invalidate();
    let core = std::sync::Arc::clone(&app.core);
    let task = cx.background_executor().spawn(async move { work(&core) });
    // Always clear `profiles_pending` and run `on_ok` on the entity even if the Wayland window closed.
    cx.spawn(async move |weak, cx| {
        let result = task.await;
        let _ = weak.update(cx, |app, cx| {
            app.profiles_pending = false;
            app.gate.invalidate();
            match result {
                Ok(value) => {
                    refresh(app, cx);
                    on_ok(app, value, cx);
                }
                Err(err) => app.problem(&err),
            }
            cx.notify();
        });
    })
    .detach();
    cx.notify();
}

/// Shared submit for every name form: validate against the cache, dispatch
/// off the UI thread and keep the typed name on failure.
pub(in crate::ui) fn submit_form(
    app: &mut ProxyFilterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let Some(form) = &app.profile_form else {
        return;
    };
    let kind = form.kind.clone();
    // A draft may have opened after the form did.
    app.drop_untouched_editors(cx);
    let has_open_draft =
        app.rule.is_some() || app.node.is_some() || app.group.is_some() || app.chain.is_some();
    if matches!(kind, FormKind::SaveCurrent) && has_open_draft {
        if let Some(form) = &mut app.profile_form {
            form.error = Some(tr::draft_blocks_save().to_owned());
        }
        cx.notify();
        return;
    }
    let name = app.profile_name.text(cx);
    let exclude = match &kind {
        FormKind::Rename(id) => Some(id.as_str()),
        _ => None,
    };
    let (taken, total) = app
        .profiles_cache
        .list()
        .map(|list| model::taken_names(list, exclude))
        .unwrap_or_default();
    let creating = matches!(
        kind,
        FormKind::NewBlank | FormKind::SaveCurrent | FormKind::Copy(_)
    );
    if let Some(issue) = model::name_issue(&name, &taken, total, creating) {
        if let Some(form) = &mut app.profile_form {
            form.error = Some(issue_text(issue).to_owned());
        }
        cx.notify();
        return;
    }
    let work_kind = kind.clone();
    let work_name = name.clone();
    spawn_profile_op(
        app,
        window,
        cx,
        move |core| match &work_kind {
            FormKind::NewBlank => {
                let profile = AppConfig::default().routing_profile(&work_name);
                core.import_profile(&work_name, profile).map(|_| ())
            }
            FormKind::SaveCurrent => core.save_profile_as(&work_name).map(|_| ()),
            FormKind::Rename(id) => core.rename_profile(id, &work_name),
            FormKind::Copy(id) => core.duplicate_profile(id, &work_name).map(|_| ()),
        },
        move |app, _, _| {
            app.profile_form = None;
            app.message(match &kind {
                FormKind::NewBlank => tr::saved_blank(&name),
                FormKind::SaveCurrent => tr::saved_current(&name),
                FormKind::Rename(_) => tr::renamed(&name),
                FormKind::Copy(_) => tr::copied_as(&name),
            });
        },
    );
}

/// Switch the routing subset to a saved snapshot off the UI thread.
pub(in crate::ui) fn switch_profile(
    app: &mut ProxyFilterApp,
    id: &str,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    app.drop_untouched_editors(cx);
    let has_proxy_draft = app.node.is_some() || app.group.is_some() || app.chain.is_some();
    let has_live_toml_draft = app
        .profile_modal
        .as_ref()
        .is_some_and(|m| m.dirty && matches!(m.target, super::modal::ModalTarget::LiveRouting));
    let has_pending_import = app.batch_io.is_some()
        || app.pending_bundle.is_some()
        || app.ports.editing()
        || has_live_toml_draft;
    if model::switch_blocker(app.rule.is_some(), has_proxy_draft, has_pending_import) {
        app.error(switch_blocker_text());
        cx.notify();
        return;
    }
    // Keep the outgoing names, so this run's records still read as names.
    crate::ui::views::connections::proxy_names(app);
    let target = id.to_owned();
    spawn_profile_op(
        app,
        window,
        cx,
        move |core| core.switch_profile(&target),
        |app, report, _| {
            app.rule_group_filter = None;
            app.rule_screen.reset_after_profile_switch();
            app.rule_screen.scroll_to_top();
            app.confirm = None;
            app.tester.result = None;
            app.message(switched_text(report.backup_name.as_deref()));
            warn_foreign_adapters(app);
        },
    );
}

/// Row delete behind the two-step confirm off the UI thread.
pub(in crate::ui) fn delete_profile(
    app: &mut ProxyFilterApp,
    id: &str,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let target = id.to_owned();
    let deleted = target.clone();
    spawn_profile_op(
        app,
        window,
        cx,
        move |core| core.delete_profile(&target),
        move |app, _, _| {
            if let Some(m) = &mut app.profile_modal {
                if matches!(
                    &m.target,
                    super::modal::ModalTarget::SavedProfile { id, .. } if id == &deleted
                ) {
                    m.target = super::modal::ModalTarget::LiveRouting;
                }
            }
            app.confirm = None;
            app.message(tr::deleted());
        },
    );
}

/// Warn once after a profile takes effect when it binds adapters that only
/// exist on Windows: those flows go out directly here instead of failing.
pub(in crate::ui) fn warn_foreign_adapters(app: &mut ProxyFilterApp) {
    let count = foreign_adapter_refs(&app.core.config.read());
    if count > 0 {
        app.warn(crate::i18n::profiles::foreign_adapters(count));
    }
}

/// Places in a profile that name an adapter this operating system cannot have.
pub(in crate::ui) fn foreign_adapter_refs(cfg: &proxyfilter_core::AppConfig) -> usize {
    use proxyfilter_core::{RuleAction, UdpEgress};
    use proxyfilter_engine::is_foreign_adapter_id as foreign;
    let action = |a: &RuleAction| matches!(a, RuleAction::DirectNic(id) if foreign(id));
    let rules = cfg.rules.iter().filter(|r| r.enabled).map(|r| {
        usize::from(action(&r.action))
            + usize::from(r.udp_action.as_ref().is_some_and(action))
            + usize::from(r.via_nic.as_deref().is_some_and(foreign))
            + usize::from(matches!(&r.udp_egress, Some(UdpEgress::Nic(id)) if foreign(id)))
    });
    let nodes = cfg
        .proxies
        .iter()
        .filter(|p| p.bind_nic_id.as_deref().is_some_and(foreign))
        .count();
    let groups = cfg
        .proxy_groups
        .iter()
        .filter(|g| g.bind_nic_id.as_deref().is_some_and(foreign))
        .count();
    rules.sum::<usize>()
        + nodes
        + groups
        + usize::from(cfg.default_rule_enabled && action(&cfg.default_action))
}

#[cfg(test)]
mod foreign_tests {
    use super::foreign_adapter_refs;
    use proxyfilter_core::{AppConfig, RoutingRule, RuleAction};

    #[test]
    fn counts_enabled_windows_adapter_bindings_only_off_windows() {
        let guid = "{FFF4C3DC-7FD4-4931-AAEB-83B8107F9054}".to_owned();
        let mut cfg = AppConfig {
            default_action: RuleAction::DirectNic(guid.clone()),
            ..AppConfig::default()
        };
        let mut on = RoutingRule {
            id: "on".into(),
            ..RoutingRule::default()
        };
        on.action = RuleAction::DirectNic(guid.clone());
        on.via_nic = Some(guid.clone());
        let mut off = on.clone();
        off.enabled = false;
        let mut local = RoutingRule {
            id: "local".into(),
            ..RoutingRule::default()
        };
        local.action = RuleAction::DirectNic("wlan0".into());
        cfg.rules = vec![on, off, local];
        let expected = if crate::core::os_is("windows") { 0 } else { 3 };
        assert_eq!(foreign_adapter_refs(&cfg), expected);
        cfg.default_rule_enabled = false;
        let expected_no_default = if crate::core::os_is("windows") { 0 } else { 2 };
        assert_eq!(foreign_adapter_refs(&cfg), expected_no_default);
    }
}
