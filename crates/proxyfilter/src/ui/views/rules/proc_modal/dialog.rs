//! The dialog around the four tabs.
use super::select::ProcQuickFilter;
use super::{
    apply, capture, connections, folder, recent, running, target, window, ProcModalState,
    ProcModalTarget, Source,
};
use crate::i18n::common;
use crate::i18n::rules::{self as rtr, pickers as ptr, programs as tr};
use crate::ui::components::hint;
use crate::ui::shell::overlay;
use crate::ui::widgets::columns;
use crate::ui::widgets::control::{refresh_button, search_input, ControlExt};
use crate::ui::widgets::motion::enter;
use crate::ui::widgets::resizable::{self, Spec};
use crate::ui::widgets::segmented::{segmented, segmented_wrap};
use crate::ui::{tokens, ProxyFilterApp};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    scroll::ScrollableElement,
    switch::Switch,
    theme::ActiveTheme,
    v_flex, Disableable, IconName, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

const SPEC: Spec = Spec {
    key: "picker",
    width: 1000.,
    height: Some(680.),
    share: (0.8, 0.86),
    most: (1700., 1100.),
    least: (520., 420.),
};

pub(in crate::ui) fn render(
    app: &ProxyFilterApp,
    cx: &Context<ProxyFilterApp>,
) -> Option<Stateful<Div>> {
    let modal = app.proc_modal.as_ref()?;
    let theme = cx.theme();
    let query = modal.query(cx);
    // The dialog's width less its border, the body's padding and the frame.
    let room = app.desk.dialog_size(&SPEC).0 - 2. - 32. - 2. - columns::FRAME;
    let list = match modal.source {
        Source::Running => running::table(app, modal, &query, room, cx),
        Source::Window => window::table(app, modal, &query, room, cx),
        Source::Recent => recent::table(app, modal, &query, room, cx),
        Source::Connections => connections::table(app, modal, &query, room, cx),
        Source::Folder => folder::table(app, modal, &query, room, cx),
    };
    let note = (modal.source == Source::Window)
        .then(|| window::note(modal))
        .flatten();
    // The list keeps a usable height; in a small window the part above the
    // footer scrolls instead of running under it.
    let body = v_flex()
        .id("program-picker-body")
        .size_full()
        .gap_2()
        .px_4()
        .py_3()
        .child(sources(modal, cx))
        .when(modal.source == Source::Folder, |col| {
            col.child(folder::chooser(modal, cx))
        })
        .child(tools(modal, cx))
        .child(enter(
            "program-picker-list",
            modal.source as u64,
            v_flex()
                .flex_1()
                .min_h(tokens::TABLE_MIN_H)
                .w_full()
                .child(list),
        ))
        .children(note.map(|note| hint(note, cx).flex_shrink_0()))
        .overflow_y_scrollbar();
    let dialog = v_flex()
        .id("program-picker-dialog")
        .rounded(tokens::CARD_RADIUS)
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .overflow_hidden()
        // Focus stays in the dialog, so Escape works after a click anywhere.
        .on_mouse_down(MouseButton::Left, overlay::keep_focus(cx))
        .child(header(modal, cx))
        .child(div().flex_1().min_h_0().w_full().child(body))
        .child(apply::footer(app, modal, cx));
    let dialog = resizable::dialog(app, SPEC, dialog, cx);
    Some(
        div()
            .id("program-picker-backdrop")
            .role(Role::Dialog)
            .aria_label(tr::title())
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .p_3()
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(0., 0., 0., 0.52))
            // Unlike a confirmation, a stray click outside must not throw a
            // selection away.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.proc_modal.as_ref().is_some_and(|m| !m.any_picked()) {
                        close(this);
                        cx.notify();
                    }
                }),
            )
            .child(dialog),
    )
}

/// Escape first gives up a drag in progress, then the dialog.
pub(in crate::ui) fn close(app: &mut ProxyFilterApp) {
    if app.proc_modal.as_mut().is_some_and(target::cancel) {
        return;
    }
    app.proc_modal = None;
}

fn header(modal: &ProcModalState, cx: &Context<ProxyFilterApp>) -> Div {
    let theme = cx.theme();
    let subtitle = match modal.target {
        ProcModalTarget::QuickCreate => tr::subtitle_create(),
        ProcModalTarget::DraftApps => tr::subtitle_draft(),
        ProcModalTarget::DraftHosts => tr::subtitle_hosts(),
    };
    h_flex()
        .flex_shrink_0()
        .w_full()
        .items_center()
        .justify_between()
        .gap_3()
        .px_4()
        .py_3()
        .border_b_1()
        .border_color(theme.border)
        .child(
            v_flex()
                .min_w_0()
                .child(
                    div()
                        .text_size(tokens::SECTION_TITLE)
                        .font_semibold()
                        .child(tr::title()),
                )
                .child(hint(subtitle, cx)),
        )
        .child(
            Button::new("program-picker-close")
                .ghost()
                .icon(IconName::Close)
                .accessibility_label(common::close())
                .tooltip(common::close())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.proc_modal = None;
                    cx.notify();
                })),
        )
}

fn sources(modal: &ProcModalState, cx: &Context<ProxyFilterApp>) -> Div {
    let tabs = segmented_wrap(
        "program-source",
        &[
            (Source::Running, tr::tab_running(modal.items.len())),
            (Source::Window, tr::tab_window().to_owned()),
            (Source::Recent, tr::tab_recent(recent::count(modal))),
            (
                Source::Connections,
                tr::tab_connections(connections::connected_count(modal)),
            ),
            (Source::Folder, tr::tab_folder().to_owned()),
        ],
        modal.source,
        |this, next, _, _| {
            if let Some(modal) = &mut this.proc_modal {
                modal.show(next);
            }
        },
        cx,
    );
    h_flex()
        .flex_shrink_0()
        .w_full()
        .items_center()
        .justify_between()
        .gap_2()
        .flex_wrap()
        .child(tabs)
        .child(target::handle(modal, cx))
}

fn tools(modal: &ProcModalState, cx: &Context<ProxyFilterApp>) -> Div {
    let filter = match modal.source {
        Source::Running => Some(segmented(
            "program-quick-filter",
            &[
                (ProcQuickFilter::All, rtr::proc_filter_all()),
                (ProcQuickFilter::Traffic, rtr::proc_filter_traffic()),
                (ProcQuickFilter::ActivePorts, rtr::proc_filter_active()),
            ],
            modal.filter,
            |this, next, _, _| {
                if let Some(modal) = &mut this.proc_modal {
                    modal.filter = next;
                }
            },
            cx,
        )),
        Source::Connections => Some(segmented(
            "program-connection-filter",
            &[
                (true, tr::connections_open()),
                (false, tr::connections_all()),
            ],
            modal.open_only,
            |this, next, _, _| {
                if let Some(modal) = &mut this.proc_modal {
                    modal.open_only = next;
                }
            },
            cx,
        )),
        Source::Window | Source::Recent | Source::Folder => None,
    };
    let loopback = (modal.source == Source::Connections).then(|| {
        h_flex()
            .items_center()
            .gap_1p5()
            .child(
                Switch::new("program-exclude-loopback")
                    .accessibility_label(ptr::exclude_loopback())
                    .checked(modal.exclude_loopback)
                    .on_change(cx.listener(|this, next: &bool, _, cx| {
                        if let Some(modal) = &mut this.proc_modal {
                            modal.exclude_loopback = *next;
                        }
                        cx.notify();
                    })),
            )
            .child(hint(ptr::exclude_loopback(), cx))
    });
    let (selectable, all_selected) = modal.selection_summary(cx);
    let refresh = refresh_button(
        "program-refresh-spin",
        Button::new("program-refresh")
            .ghost()
            .icon(IconName::RefreshCw)
            .accessibility_label(rtr::reread())
            .tooltip(rtr::reread())
            .disabled(modal.loading),
        cx.listener(|this, _, _, cx| {
            capture(this, cx);
            cx.notify();
        }),
        IconName::RefreshCw,
        modal.loading,
        cx,
    );
    h_flex()
        .flex_shrink_0()
        .w_full()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(
            div()
                .flex_1()
                .min_w(px(200.))
                .child(search_input(&modal.search, tr::search())),
        )
        .children(filter)
        .children(loopback)
        .child(
            Button::new("program-tick-all")
                .text_label(if all_selected {
                    common::deselect_all()
                } else {
                    tr::tick_all()
                })
                .disabled(selectable == 0)
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(modal) = &mut this.proc_modal {
                        modal.toggle_visible_all(cx);
                    }
                    cx.notify();
                })),
        )
        .when(
            matches!(
                modal.source,
                Source::Running | Source::Recent | Source::Connections
            ),
            |row| row.child(refresh),
        )
}
