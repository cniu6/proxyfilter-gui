//! 「Profile library」 card: paged rows with inline rename/copy forms,
//! two-step delete and a per-row export picker. Mutations go through `ops`
//! so the quick bar and this page share one cache and one code path.
mod export;
mod rows;

use self::rows::row_view;
use super::{
    model::{self, FormKind},
    name_form, ops,
};
use crate::i18n::profiles as tr;
use crate::ui::{
    components::{card, hint, section_header},
    controls, ProxyFiterApp,
};
use gpui_kit::component::{button::Button, h_flex, theme::ActiveTheme, v_flex, Sizable};
use gpui_kit::*;
use proxyfiter_core::profiles::ProfileInfo;

const PAGE: usize = 8;

pub(super) fn render(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Div {
    let cache = &app.profiles_cache;
    let mut card = card(cx).child(section_header(
        tr::library_title(),
        tr::library_hint(),
        Some(header_controls(cx).into_any_element()),
        cx,
    ));
    if cache.list().is_some() && cache.active().is_none() {
        card = card.child(
            h_flex()
                .items_center()
                .gap_2()
                .child(hint(tr::unarchived(), cx))
                .child(open_button(
                    "profile-unarchived-save",
                    tr::save_as(),
                    FormKind::SaveCurrent,
                    cx,
                )),
        );
    }
    if matches!(
        app.profile_form.as_ref().map(|form| &form.kind),
        Some(FormKind::NewBlank | FormKind::SaveCurrent)
    ) {
        card = card.children(name_form(app, cx));
    }
    if let Some(error) = cache.error() {
        card = card.child(
            h_flex()
                .items_center()
                .gap_2()
                .child(
                    hint(tr::read_error(error.to_owned()), cx)
                        .text_color(cx.theme().danger)
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                )
                .child(retry_button(cx)),
        );
    }
    match cache.list() {
        None if cache.error().is_none() => card.child(hint(tr::reading(), cx)),
        Some(list) => card.child(list_body(app, list, cx)),
        None => card,
    }
}

fn header_controls(cx: &Context<ProxyFiterApp>) -> Div {
    h_flex()
        .gap_1()
        .items_center()
        .flex_wrap()
        .child(open_button(
            "profile-new-blank",
            tr::new_blank(),
            FormKind::NewBlank,
            cx,
        ))
        .child(open_button(
            "profile-save-current",
            tr::save_as(),
            FormKind::SaveCurrent,
            cx,
        ))
        .child(
            Button::new("profiles-refresh")
                .small()
                .outline()
                .label(tr::refresh())
                .on_click(cx.listener(|this, _, _, cx| {
                    ops::refresh(this, cx);
                    cx.notify();
                })),
        )
}

fn retry_button(cx: &Context<ProxyFiterApp>) -> Button {
    Button::new("profiles-retry")
        .small()
        .outline()
        .label(tr::retry())
        .on_click(cx.listener(|this, _, _, cx| {
            ops::refresh(this, cx);
            cx.notify();
        }))
}

fn open_button(
    id: &'static str,
    label: &'static str,
    kind: FormKind,
    cx: &Context<ProxyFiterApp>,
) -> Button {
    Button::new(id)
        .small()
        .outline()
        .label(label)
        .on_click(cx.listener(move |this, _, window, cx| {
            ops::open_form(this, kind.clone(), "", window, cx);
            cx.notify();
        }))
}

fn list_body(app: &ProxyFiterApp, list: &[ProfileInfo], cx: &Context<ProxyFiterApp>) -> Div {
    let rows = model::rows(list, app.profiles_cache.active());
    if rows.is_empty() {
        return hint(tr::empty_library(), cx);
    }
    let total = rows.len();
    let pages = total.div_ceil(PAGE).max(1);
    let page = app.profile_page.min(pages - 1);
    let mut body = v_flex().gap_2();
    for (offset, row) in rows.iter().skip(page * PAGE).take(PAGE).enumerate() {
        body = body.child(row_view(app, row, page * PAGE + offset, cx));
    }
    body.child(controls::pager_sized(
        "profile-page",
        total,
        page,
        PAGE,
        |app: &mut ProxyFiterApp, index: usize| app.profile_page = index,
        cx,
    ))
}
