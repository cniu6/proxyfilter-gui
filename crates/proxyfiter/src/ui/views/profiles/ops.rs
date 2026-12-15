//! Shared profile mutations and the inline name form for the quick bar and
//! the profiles page. Every successful write invalidates the shared cache
//! and refetches immediately instead of waiting for the next throttled tick.
use super::model::{self, FormKind, ProfileForm};
use crate::core::UnifiedCore;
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

fn spawn_profile_op<T: Send + 'static>(
    app: &mut ProxyFiterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFiterApp>,
    work: impl FnOnce(&UnifiedCore) -> anyhow::Result<T> + Send + 'static,
    on_ok: impl FnOnce(&mut ProxyFiterApp, T, &mut Window, &mut Context<ProxyFiterApp>) + 'static,
) {
    let frame = app.frame();
    if app.profiles_pending || !app.allows(frame) {
        return;
    }
    app.profiles_pending = true;
    app.gate.invalidate();
    let core = std::sync::Arc::clone(&app.core);
    let task = cx.background_executor().spawn(async move { work(&core) });
    cx.spawn_in(window, async move |weak, cx| {
        let result = task.await;
        let _ = weak.update_in(cx, |app, window, cx| {
            app.profiles_pending = false;
            app.gate.invalidate();
            match result {
                Ok(value) => {
                    on_ok(app, value, window, cx);
                    refresh(app, cx);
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
    app: &mut ProxyFiterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFiterApp>,
) {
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
        move |app, _, _, _| {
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
    app: &mut ProxyFiterApp,
    id: &str,
    window: &mut Window,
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
    let target = id.to_owned();
    spawn_profile_op(
        app,
        window,
        cx,
        move |core| core.switch_profile(&target),
        |app, report, _, _| {
            app.rule_screen.reset_after_profile_switch();
            app.rule_page = 0;
            app.node_page = 0;
            app.confirm = None;
            app.pending_import = None;
            app.tester.result = None;
            app.message(switched_text(report.backup_name.as_deref()));
        },
    );
}

/// Row delete behind the two-step confirm off the UI thread.
pub(in crate::ui) fn delete_profile(
    app: &mut ProxyFiterApp,
    id: &str,
    window: &mut Window,
    cx: &mut Context<ProxyFiterApp>,
) {
    let target = id.to_owned();
    spawn_profile_op(
        app,
        window,
        cx,
        move |core| core.delete_profile(&target),
        |app, _, _, _| {
            app.confirm = None;
            app.profile_page = 0;
            app.message(tr::deleted());
        },
    );
}

/// 「Import as profile」— stores the previewed routing snapshot off the UI thread, never activates.
pub(in crate::ui) fn import_named(
    app: &mut ProxyFiterApp,
    name: &str,
    profile: RoutingProfile,
    window: &mut Window,
    cx: &mut Context<ProxyFiterApp>,
) {
    let work_name = name.to_owned();
    let msg_name = work_name.clone();
    spawn_profile_op(
        app,
        window,
        cx,
        move |core| core.import_profile(&work_name, profile).map(|_| ()),
        move |app, _, _, _| {
            app.pending_import = None;
            app.confirm = None;
            app.message(tr::imported_as(msg_name));
        },
    );
}
