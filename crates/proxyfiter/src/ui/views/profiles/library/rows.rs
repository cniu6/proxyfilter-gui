//! One library row: title + 「Current」 badge + summary/modified hints,
//! the action cluster and the anchored inline form.
use super::export::export_row;
use crate::i18n::{common, profiles as tr};
use crate::ui::views::profiles::model::{self, FormKind, ProfileExport, ProfileRow, RowKind};
use crate::ui::views::profiles::{name_form, ops};
use crate::ui::{components::hint, controls, Confirm, ProxyFiterApp};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, Disableable, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::ExportFormat;

pub(super) fn row_view(
    app: &ProxyFiterApp,
    row: &ProfileRow,
    index: usize,
    cx: &Context<ProxyFiterApp>,
) -> Div {
    // The synthetic trailing entry is a hint, never an actionable row.
    if row.kind == RowKind::Overflow {
        return hint(row.error.clone().unwrap_or_else(|| row.title.clone()), cx);
    }
    let mut view = v_flex().gap_1().child(
        h_flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_medium()
                    .text_color(cx.theme().foreground)
                    .child(row.title.clone()),
            )
            .when(row.is_active, |line| line.child(current_badge(cx)))
            .child(actions(app, row, index, cx)),
    );
    if let Some(summary) = &row.summary {
        view = view.child(hint(summary.clone(), cx));
    }
    if let Some(modified) = &row.modified {
        view = view.child(hint(tr::modified(modified.clone()), cx));
    }
    if row.kind == RowKind::Corrupt {
        view = view.child(
            hint(
                row.error
                    .clone()
                    .unwrap_or_else(|| tr::corrupt_fallback().to_owned()),
                cx,
            )
            .text_color(cx.theme().warning),
        );
    }
    let form_targets = matches!(
        app.profile_form.as_ref().map(|form| &form.kind),
        Some(FormKind::Rename(id) | FormKind::Copy(id)) if id == &row.id
    );
    if form_targets {
        view = view.children(name_form(app, cx));
    }
    if app
        .profile_export
        .as_ref()
        .is_some_and(|open| open.id == row.id)
    {
        view = view.child(export_row(app, row, cx));
    }
    view
}

fn current_badge(cx: &App) -> Div {
    div()
        .flex_shrink_0()
        .text_xs()
        .px_1()
        .rounded(px(4.))
        .bg(cx.theme().primary.opacity(0.15))
        .text_color(cx.theme().primary)
        .child(tr::current_badge())
}

fn actions(
    app: &ProxyFiterApp,
    row: &ProfileRow,
    index: usize,
    cx: &Context<ProxyFiterApp>,
) -> Div {
    let corrupt = row.kind == RowKind::Corrupt;
    h_flex()
        .gap_1()
        .items_center()
        .flex_shrink_0()
        .when(!corrupt, |line| {
            line.child(switch_button(row, cx))
                .child(copy_button(row, cx))
                .child(rename_button(row, cx))
                .child(export_button(app, row, cx))
        })
        .child(delete_control(app, row, index, cx))
}

fn switch_button(row: &ProfileRow, cx: &Context<ProxyFiterApp>) -> Button {
    let id = row.id.clone();
    Button::new(format!("profile-{id}-switch"))
        .small()
        .outline()
        .label(tr::switch())
        .disabled(row.is_active)
        .on_click(cx.listener(move |this, _, window, cx| {
            ops::switch_profile(this, &id, window, cx);
        }))
}

fn copy_button(row: &ProfileRow, cx: &Context<ProxyFiterApp>) -> Button {
    let id = row.id.clone();
    let title = row.title.clone();
    Button::new(format!("profile-{id}-copy"))
        .small()
        .outline()
        .label(tr::copy())
        .on_click(cx.listener(move |this, _, window, cx| {
            let taken = this
                .profiles_cache
                .list()
                .map(|list| model::taken_names(list, None).0)
                .unwrap_or_default();
            let default = model::copy_default(&title, &taken);
            ops::open_form(this, FormKind::Copy(id.clone()), default, window, cx);
            cx.notify();
        }))
}

fn rename_button(row: &ProfileRow, cx: &Context<ProxyFiterApp>) -> Button {
    let id = row.id.clone();
    let title = row.title.clone();
    Button::new(format!("profile-{id}-rename"))
        .small()
        .outline()
        .label(tr::rename())
        .on_click(cx.listener(move |this, _, window, cx| {
            ops::open_form(
                this,
                FormKind::Rename(id.clone()),
                title.clone(),
                window,
                cx,
            );
            cx.notify();
        }))
}

fn export_button(app: &ProxyFiterApp, row: &ProfileRow, cx: &Context<ProxyFiterApp>) -> Button {
    let id = row.id.clone();
    let open = app
        .profile_export
        .as_ref()
        .is_some_and(|export| export.id == row.id);
    Button::new(format!("profile-{id}-export"))
        .small()
        .outline()
        .label(if open {
            tr::collapse_export()
        } else {
            tr::export()
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            this.profile_export = match &this.profile_export {
                Some(current) if current.id == id => None,
                _ => Some(ProfileExport {
                    id: id.clone(),
                    format: ExportFormat::Toml,
                }),
            };
            cx.notify();
        }))
}

fn delete_control(
    app: &ProxyFiterApp,
    row: &ProfileRow,
    index: usize,
    cx: &Context<ProxyFiterApp>,
) -> Div {
    if row.is_active {
        return h_flex().child(
            Button::new(format!("profile-{}-delete", row.id))
                .small()
                .ghost()
                .label(common::delete())
                .disabled(true)
                .tooltip(tr::delete_active_tip()),
        );
    }
    controls::deletion(app, Confirm::DeleteProfile(row.id.clone()), index, cx)
}
