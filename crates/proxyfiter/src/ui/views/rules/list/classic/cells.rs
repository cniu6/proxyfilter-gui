//! Interactive and fixed-format cells for the classic table, plus the pinned
//! default-action row. Every control here sits inside `shielded`, which stops
//! mouse-down propagation so it cannot trigger the row's select handler.
use super::super::super::nav_state::{disabled_reason, ActionState, RowAction};
use super::super::super::rows::{ActionKind, RuleRow};
use super::super::hit_bar;
use super::super::{enable_control, shielded};
use crate::i18n::rules::list as tr;
use crate::ui::components::hint;
use crate::ui::views::rules::actions::edit_default_action;
use crate::ui::widgets::pill::{action_pill, position_badge, tag_pill, TagTone};
use crate::ui::ProxyFiterApp;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, Disableable, IconName, Sizable, StyledExt,
};
use gpui_kit::*;
use proxyfiter_core::{Move, TransportProtocol};

pub(super) fn enable(row: &RuleRow, cx: &Context<ProxyFiterApp>) -> Div {
    enable_control(row, cx)
}

pub(super) fn position(row: &RuleRow, cx: &Context<ProxyFiterApp>) -> Div {
    position_badge(row.position, cx)
}

pub(super) fn ports(row: &RuleRow, cx: &Context<ProxyFiterApp>) -> Div {
    if row.ports.is_empty() {
        return hint(tr::any(), cx);
    }
    div()
        .text_sm()
        .truncate()
        .text_ellipsis_middle()
        .child(row.ports.join("; "))
}

pub(super) fn proto(row: &RuleRow, cx: &Context<ProxyFiterApp>) -> Div {
    let label = if row.protocol == TransportProtocol::Any {
        tr::all()
    } else {
        row.protocol.label()
    };
    tag_pill(label, TagTone::Neutral, cx)
}

pub(super) fn action(row: &RuleRow, cx: &Context<ProxyFiterApp>) -> Div {
    let mut cell = v_flex()
        .gap_0p5()
        .min_w_0()
        .items_start()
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

pub(super) fn hits(row: &RuleRow, cx: &Context<ProxyFiterApp>) -> Div {
    v_flex()
        .gap_1()
        .items_start()
        .child(hint(tr::count_times(row.hit_count), cx))
        .child(div().w_full().child(hit_bar(row.hit_ratio, cx)))
}

/// ▲▼ pair sharing `nav_state::disabled_reason` with the toolbar buttons.
pub(super) fn reorder(row: &RuleRow, state: ActionState, cx: &Context<ProxyFiterApp>) -> Div {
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
/// cell stays aligned; 「更改…」 takes the reorder column's slot.
pub(super) fn default_row(
    cols: &[super::super::columns::Col],
    kind: &ActionKind,
    label: &str,
    cx: &Context<ProxyFiterApp>,
) -> Div {
    use super::super::columns::cell_box;
    let theme = cx.theme().clone();
    let mut el = h_flex()
        .w_full()
        .items_center()
        .gap_2()
        .px_3()
        .py_2()
        .border_t_1()
        .border_color(theme.border)
        .bg(theme.muted.opacity(0.3))
        // Same 3px rail spacer as data rows and the header.
        .child(div().w(px(3.)).flex_shrink_0());
    for col in cols {
        match col.key {
            "enable" => continue,
            "pos" => {
                el = el.child(
                    div()
                        .w(px(84.))
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .truncate()
                        .child(tr::default()),
                );
                continue;
            }
            _ => {}
        }
        let inner = match col.key {
            "name" => div()
                .text_sm()
                .font_semibold()
                .truncate()
                .child(tr::unmatched())
                .into_any_element(),
            "action" => action_pill(*kind, label.to_owned(), cx).into_any_element(),
            "reorder" => edit_default_action(cx).into_any_element(),
            _ => div().into_any_element(),
        };
        el = el.child(cell_box(col.kind).child(inner));
    }
    // Transparent side borders match the data rows' 1px inset so the pinned
    // row's cells stay aligned; the visible separator stays the top border.
    div()
        .border_x_1()
        .border_color(theme.border.opacity(0.))
        .child(el)
}
