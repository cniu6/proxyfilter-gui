//! Details of the focused line: one connection, or a program's totals. Beside
//! the table where there is room, with an edge to drag; below it otherwise.
use super::lines::Program;
use super::table::{clipped, state_text};
use super::{display, tr};
use crate::format::{format_bps, format_bytes};
use crate::i18n::desk;
use crate::ui::tokens::{BODY, CAPTION, CARD_RADIUS, TABLE_TEXT};
use crate::ui::widgets::{dense_table as dt, side_panel};
use crate::ui::ProxyFilterApp;
use crate::ui::{app_icons, app_names};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{h_flex, theme::ActiveTheme, v_flex, IconName, StyledExt};
use gpui_kit::*;
use proxyfilter_core::{ConnectionRecord, ConnectionState};

pub(super) fn connection(
    app: &ProxyFilterApp,
    row: &ConnectionRecord,
    beside: bool,
    names: &display::ProxyNames,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let named = display::action_named(row, names);
    let speed = app.conn_view.speed(row.id);
    let mut fields: Vec<(&'static str, String)> = display::details(row)
        .into_iter()
        .map(|(label, value)| {
            if label == tr::action() {
                (label, named.clone())
            } else {
                (label, value)
            }
        })
        .collect();
    if row.state == ConnectionState::Active {
        let at = fields.len() - 1;
        fields.insert(at, (desk::col_down_rate(), format_bps(speed.down)));
        fields.insert(at + 1, (desk::col_up_rate(), format_bps(speed.up)));
    }
    panel(
        app,
        row,
        display::endpoint(&row.dst_host, row.dst_port),
        state_text(row.state, None, cx),
        fields,
        beside,
        cx,
    )
}

pub(super) fn program(
    app: &ProxyFilterApp,
    program: &Program,
    beside: bool,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let first = program.first();
    let of = |state| program.rows.iter().filter(|r| r.state == state).count();
    let states = [
        ConnectionState::Active,
        ConnectionState::Closed,
        ConnectionState::Blocked,
        ConnectionState::Error,
    ];
    let mut fields = vec![
        (desk::col_down_rate(), format_bps(program.speed.down)),
        (desk::col_up_rate(), format_bps(program.speed.up)),
        (tr::col_down(), format_bytes(program.down)),
        (tr::col_up(), format_bytes(program.up)),
    ];
    fields.extend(
        states
            .into_iter()
            .map(|state| (display::state_label(state), of(state).to_string())),
    );
    let count = program.rows.len();
    panel(app, first, desk::count(count), div(), fields, beside, cx)
}

#[allow(clippy::too_many_arguments)]
fn panel(
    app: &ProxyFilterApp,
    row: &ConnectionRecord,
    subtitle: String,
    state: Div,
    fields: Vec<(&'static str, String)>,
    beside: bool,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let theme = cx.theme();
    let close = Button::new("conn-detail-close")
        .ghost()
        .icon(IconName::Close)
        .tooltip(tr::close_detail())
        .accessibility_label(tr::close_detail())
        .on_click(cx.listener(|this, _, _, cx| {
            this.conn_view.focus = None;
            cx.notify();
        }));
    let title = h_flex()
        .flex_shrink_0()
        .w_full()
        .items_center()
        .gap_2()
        .px_3()
        .py_2p5()
        .border_b_1()
        .border_color(theme.border)
        .child(app_icons::app_icon(
            &row.process_path,
            &row.process_name,
            28.,
            cx,
        ))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    clipped(app_names::title(
                        &row.process_path,
                        display::process_name(row),
                    ))
                    .text_size(BODY)
                    .font_semibold(),
                )
                .child(dt::muted(subtitle, cx).text_size(CAPTION)),
        )
        .child(state.flex_shrink_0().text_size(CAPTION))
        .child(close);
    let fields = fields.into_iter().map(|(label, value)| {
        h_flex()
            .min_w_0()
            .items_start()
            .gap_3()
            .py(px(5.))
            .pr_3()
            .child(
                div()
                    .w(px(96.))
                    .flex_shrink_0()
                    .text_size(CAPTION)
                    .text_color(theme.muted_foreground)
                    .child(label),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(TABLE_TEXT)
                    .text_color(theme.foreground)
                    .child(value),
            )
    });
    let list = div()
        .id("conn-detail-fields")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .pl_3()
        .py_1p5();
    let list = if beside {
        list.children(fields.map(|f| f.w_full()))
    } else {
        list.child(
            h_flex()
                .w_full()
                .flex_wrap()
                .children(fields.map(|f| f.w_1_2())),
        )
    };
    let card = v_flex()
        .size_full()
        .min_h_0()
        .overflow_hidden()
        .rounded(CARD_RADIUS)
        .bg(theme.secondary)
        .border_1()
        .border_color(theme.border)
        .child(title)
        .child(list);
    if beside {
        side_panel::beside(app, card, cx)
    } else {
        div().flex_shrink_0().w_full().h(px(196.)).child(card)
    }
}
