//! Shared profile mutations and the inline name form for the quick bar and
//! the profiles page. Every successful write invalidates the shared cache
//! and refetches immediately instead of waiting for the next throttled tick.
use super::model::{self, FormKind, ProfileForm};
use crate::i18n::profiles as tr;
use crate::i18n::profiles::form::issue_text;
use crate::i18n::profiles::ops::{switch_blocker_text, switched_text};
use crate::ui::ProxyFiterApp;
use gpui_kit::*;
use proxyfiter_core::{AppConfig, RoutingProfile};

/// Invalidate the shared cache and refetch immediately (manual 刷新/重试).
pub(in crate::ui) fn refresh(app: &mut ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) {
    app.profiles_cache.invalidate();
    let core = app.core.clone();
    app.profiles_cache.poll(&core, cx);
}

/// Open the single inline name form, pre-filling `default`. Any previously
/// open form is replaced; callers pass an already collision-free default.
pub(in crate::ui) fn open_form(
    app: &mut ProxyFiterApp,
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

/// Shared submit for every name form: validate against the cache, dispatch
/// to the matching op and keep the typed name on failure.
pub(in crate::ui) fn submit_form(app: &mut ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) {
    let Some(form) = &app.profile_form else {
        return;
    };
    let kind = form.kind.clone();
    // A draft or pending import may have opened after the form did.
    if matches!(kind, FormKind::SaveCurrent)
        && (app.rule.is_some() || app.node.is_some() || app.pending_import.is_some())
    {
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
    let result = match &kind {
        FormKind::NewBlank => save_blank(app, &name, cx),
        FormKind::SaveCurrent => save_current(app, &name, cx),
        FormKind::Rename(id) => rename(app, id, &name, cx),
        FormKind::Copy(id) => duplicate(app, id, &name, cx),
    };
    match result {
        Ok(()) => {
            app.profile_form = None;
            app.message(match &kind {
                FormKind::NewBlank => tr::saved_blank(&name),
                FormKind::SaveCurrent => tr::saved_current(&name),
                FormKind::Rename(_) => tr::renamed(&name),
                FormKind::Copy(_) => tr::copied_as(&name),
            });
        }
        Err(err) => {
            // Show only a localized problem description with a fixed event
            // code; never expose the raw error chain.
            app.problem(&err);
        }
    }
    cx.notify();
}

/// Switch the routing subset to a saved snapshot. The pre-check and the
/// post-switch list reset live here so the quick bar and the page agree.
pub(in crate::ui) fn switch_profile(
    app: &mut ProxyFiterApp,
    id: &str,
    cx: &mut Context<ProxyFiterApp>,
) {
    if model::switch_blocker(
        app.rule.is_some(),
        app.node.is_some(),
        app.pending_import.is_some(),
    ) {
        app.error(switch_blocker_text());
        cx.notify();
        return;
    }
    match app.core.switch_profile(id) {
        Ok(report) => {
            app.rule_screen.reset_after_profile_switch();
            app.rule_page = 0;
            app.node_page = 0;
            refresh(app, cx);
            app.message(switched_text(report.backup_name.as_deref()));
        }
        Err(err) => app.problem(&err),
    }
    cx.notify();
}

/// 「Save current as a profile」— stores the live routing and activates it.
pub(in crate::ui) fn save_current(
    app: &mut ProxyFiterApp,
    name: &str,
    cx: &mut Context<ProxyFiterApp>,
) -> anyhow::Result<()> {
    app.core.save_profile_as(name)?;
    refresh(app, cx);
    Ok(())
}

/// 「New blank profile」— stores an empty routing snapshot without activating it.
pub(in crate::ui) fn save_blank(
    app: &mut ProxyFiterApp,
    name: &str,
    cx: &mut Context<ProxyFiterApp>,
) -> anyhow::Result<()> {
    let profile = AppConfig::default().routing_profile(name);
    app.core.import_profile(name, profile)?;
    refresh(app, cx);
    Ok(())
}

/// Row duplicate; the active profile copies the running routing.
pub(in crate::ui) fn duplicate(
    app: &mut ProxyFiterApp,
    id: &str,
    name: &str,
    cx: &mut Context<ProxyFiterApp>,
) -> anyhow::Result<()> {
    app.core.duplicate_profile(id, name)?;
    refresh(app, cx);
    Ok(())
}

/// Row rename; pure library IO, no commit needed.
pub(in crate::ui) fn rename(
    app: &mut ProxyFiterApp,
    id: &str,
    name: &str,
    cx: &mut Context<ProxyFiterApp>,
) -> anyhow::Result<()> {
    app.core.rename_profile(id, name)?;
    refresh(app, cx);
    Ok(())
}

/// Row delete behind the two-step confirm; returns whether it succeeded.
pub(in crate::ui) fn delete_profile(
    app: &mut ProxyFiterApp,
    id: &str,
    cx: &mut Context<ProxyFiterApp>,
) -> bool {
    match app.core.delete_profile(id) {
        Ok(()) => {
            refresh(app, cx);
            app.message(tr::deleted());
            true
        }
        Err(err) => {
            app.problem(&err);
            false
        }
    }
}

/// 「Import as profile」— stores the previewed routing snapshot, never activates.
pub(in crate::ui) fn import_named(
    app: &mut ProxyFiterApp,
    name: &str,
    profile: RoutingProfile,
    cx: &mut Context<ProxyFiterApp>,
) -> anyhow::Result<()> {
    app.core.import_profile(name, profile)?;
    refresh(app, cx);
    Ok(())
}
