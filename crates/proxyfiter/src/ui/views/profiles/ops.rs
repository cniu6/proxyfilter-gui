//! Shared profile mutations and the inline name form for the quick bar and
//! the profiles page. Every successful write invalidates the shared cache
//! and refetches immediately instead of waiting for the next throttled tick.
use super::model::{self, FormKind, ProfileForm};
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
/// to the matching op and keep the typed name on failure. The quick-bar
/// save-as and the page-level forms land here so both stay identical.
pub(in crate::ui) fn submit_form(app: &mut ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) {
    let Some(form) = &app.profile_form else {
        return;
    };
    let kind = form.kind.clone();
    // 「保存当前为新档案」 keeps the old quick-bar gate: a draft or a pending
    // import may have opened after the form did.
    if matches!(kind, FormKind::SaveCurrent)
        && (app.rule.is_some() || app.node.is_some() || app.pending_import.is_some())
    {
        if let Some(form) = &mut app.profile_form {
            form.error = Some("请先保存或放弃当前编辑，再保存配置档案".to_owned());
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
            form.error = Some(model::name_issue_text(issue).to_owned());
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
                FormKind::NewBlank => format!("已创建空白档案「{name}」，可在列表中切换"),
                FormKind::SaveCurrent => format!("已保存为配置档案「{name}」"),
                FormKind::Rename(_) => format!("档案已重命名为「{name}」"),
                FormKind::Copy(_) => format!("已复制为「{name}」"),
            });
        }
        Err(err) => {
            if let Some(form) = &mut app.profile_form {
                form.error = Some(format!("{err:#}"));
            }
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
    if let Some(reason) = model::switch_blocker(
        app.rule.is_some(),
        app.node.is_some(),
        app.pending_import.is_some(),
    ) {
        app.error(reason);
        cx.notify();
        return;
    }
    match app.core.switch_profile(id) {
        Ok(report) => {
            app.rule_screen.reset_after_profile_switch();
            app.rule_page = 0;
            app.node_page = 0;
            refresh(app, cx);
            let mut text = "已切换配置档案".to_owned();
            if let Some(backup) = report.backup_name {
                text.push_str(&format!("，已备份为「{backup}」"));
            }
            app.message(text);
        }
        Err(err) => app.error(err),
    }
    cx.notify();
}

/// 「保存当前为新档案」— stores the live routing and activates it.
pub(in crate::ui) fn save_current(
    app: &mut ProxyFiterApp,
    name: &str,
    cx: &mut Context<ProxyFiterApp>,
) -> anyhow::Result<()> {
    app.core.save_profile_as(name)?;
    refresh(app, cx);
    Ok(())
}

/// 「新建空白档案」— stores an empty routing snapshot without activating it.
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
            app.message("档案已删除");
            true
        }
        Err(err) => {
            app.error(err);
            false
        }
    }
}

/// 「导入为新档案」— stores the previewed routing snapshot, never activates.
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
