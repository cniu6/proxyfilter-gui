//! Interactive and fixed-format cells for the classic table, plus the pinned
//! default-action row. Every control here sits inside `shielded`, which stops
//! mouse-down propagation so it cannot trigger the row's select handler.
use super::super::super::nav_state::{disabled_reason, ActionState, RowAction, DEFAULT_RULE_ID};
use super::super::super::rows::{ActionKind, RuleRow};
use super::super::hit_bar;
use super::super::{drag_grip, enable_control, shielded};
use crate::i18n::rules::list as tr;
use crate::ui::components::hint;
use crate::ui::tokens::TABLE_TEXT;
use crate::ui::views::rules::actions::{edit_default_action, open_default_editor};
use crate::ui::widgets::data_table;
use crate::ui::widgets::pill::{action_pill, position_badge, tag_pill, TagTone};
use crate::ui::ProxyFilterApp;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    switch::Switch,
    theme::ActiveTheme,
    v_flex, Disableable, IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{Move, TransportProtocol};

pub(super) fn enable(row: &RuleRow, cx: &Context<ProxyFilterApp>) -> Div {
    h_flex()
        .w_full()
        .items_center()
        .justify_end()
        .child(enable_control(row, cx))
}

pub(super) fn position(row: &RuleRow, can_drag: bool, cx: &Context<ProxyFilterApp>) -> Div {
    h_flex()
        .items_center()
        .gap_1()
        .when(can_drag, |r| r.child(drag_grip(cx)))
        .child(position_badge(row.position, cx))
}

pub(super) fn ports(row: &RuleRow, cx: &Context<ProxyFilterApp>) -> Div {
    if row.ports.is_empty() {
        return hint(tr::any(), cx);
    }
    div()
        .text_size(TABLE_TEXT)
        .truncate()
        .text_ellipsis_middle()
        .child(row.ports.join("; "))
}

pub(super) fn proto(row: &RuleRow, cx: &Context<ProxyFilterApp>) -> Div {
    let label = if row.protocol == TransportProtocol::Any {
        tr::all()
    } else {
        row.protocol.label()
    };
    h_flex()
        .items_center()
        .child(tag_pill(label, TagTone::Neutral, cx))
}

pub(super) fn action(row: &RuleRow, cx: &Context<ProxyFilterApp>) -> Div {
    let mut cell = h_flex()
        .gap_1()
        .min_w_0()
        .items_center()
        .overflow_hidden()
        .child(action_pill(row.action.kind, row.action.label.clone(), cx));
    if let Some(udp) = &row.action.udp_label {
        cell = cell.child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .truncate()
                .child(udp.clone()),
        );
    }
    if let Some(nic) = &row.action.nic_label {
        cell = cell.child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .truncate()
                .child(tr::via(nic)),
        );
    }
    cell
}

pub(super) fn hits(row: &RuleRow, cx: &Context<ProxyFilterApp>) -> Div {
    v_flex()
        .gap_1()
        .items_start()
        .child(hint(tr::count_times(row.hit_count), cx))
        .child(div().w_full().child(hit_bar(row.hit_ratio, cx)))
}

/// ▲▼ pair sharing `nav_state::disabled_reason` with the toolbar buttons.
pub(super) fn reorder(row: &RuleRow, state: ActionState, cx: &Context<ProxyFilterApp>) -> Div {
    let arrow =
        |key: &'static str, icon: IconName, action: RowAction, how: Move, tip: &'static str| {
            let reason = disabled_reason(&state, action);
            let rid = row.id.clone();
            let name = row.name.clone();
            Button::new(format!("rule-{key}-{}", row.id))
                .xsmall()
                .ghost()
                .icon(icon)
                .accessibility_label(tr::rule_hint(tip, name))
                .tooltip(reason.unwrap_or(tip))
                .disabled(reason.is_some())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.reorder_rule(&rid, how, window, cx);
                }))
        };
    shielded(
        h_flex()
            .items_center()
            .gap_0p5()
            .child(arrow(
                "up",
                IconName::ArrowUp,
                RowAction::Up,
                Move::Up,
                tr::up(),
            ))
            .child(arrow(
                "down",
                IconName::ArrowDown,
                RowAction::Down,
                Move::Down,
                tr::down(),
            )),
    )
}

/// Pinned fallback row: it walks the same column list as data rows so every
/// cell stays aligned, displays `Any` across match columns like Proxifier,
/// and supports selecting/double-clicking to edit fallback action (never deleted).
pub(super) fn default_row(
    app: &ProxyFilterApp,
    cols: &[super::super::columns::Col],
    kind: &ActionKind,
    label: &str,
    hit: bool,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    use super::super::columns::cell_box;
    let theme = cx.theme().clone();
    let selected = app.rule_screen.selected.as_deref() == Some(DEFAULT_RULE_ID);
    let mut el = h_flex()
        .id("rule-row-default")
        .h(px(36.))
        .w_full()
        .items_center()
        .gap_2()
        .px_3()
        .border_t_1()
        .border_color(if hit { theme.success } else { theme.border })
        .bg(if selected {
            theme.sidebar_accent
        } else {
            theme.muted.opacity(0.3)
        })
        .when(!selected, |r| r.hover(|s| s.bg(theme.muted.opacity(0.55))))
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, event: &MouseDownEvent, window, cx| {
                if event.click_count == 2 {
                    open_default_editor(this, window, cx);
                } else {
                    this.rule_screen.selected = Some(DEFAULT_RULE_ID.to_owned());
                    this.confirm = None;
                    cx.notify();
                }
            }),
        )
        // Same 3px rail spacer as data rows and the header.
        .child(data_table::row_rail(selected, theme.primary));
    for col in cols {
        let inner = match col.key {
            "enable" => h_flex()
                .w_full()
                .items_center()
                .justify_end()
                .child(shielded(
                    Switch::new("rule-default-enabled")
                        .checked(true)
                        .disabled(true)
                        .tooltip(tr::default_immutable()),
                ))
                .into_any_element(),
            "pos" => h_flex()
                .items_center()
                .child(tag_pill(tr::default(), TagTone::Neutral, cx))
                .into_any_element(),
            "name" => div()
                .text_size(TABLE_TEXT)
                .font_semibold()
                .truncate()
                .child(tr::default_rule_title())
                .into_any_element(),
            "apps" | "hosts" | "ports" => hint(tr::any(), cx).into_any_element(),
            "proto" => h_flex()
                .items_center()
                .child(tag_pill(tr::all(), TagTone::Neutral, cx))
                .into_any_element(),
            "action" => h_flex()
                .items_center()
                .child(action_pill(*kind, label.to_owned(), cx))
                .into_any_element(),
            "hits" => hint("—", cx).into_any_element(),
            "reorder" => shielded(edit_default_action(cx)).into_any_element(),
            _ => div().into_any_element(),
        };
        el = el.child(cell_box(col.kind).child(inner));
    }
    el
}
