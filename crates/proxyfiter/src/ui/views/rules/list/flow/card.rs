//! The card beside each flow node: name + ops head, the one-sentence
//! condition with chips, and the action pills with the hit bar. Button
//! semantics come from `actions`/`nav_state`, never duplicated.
use super::super::super::actions;
use super::super::super::nav_state::{disabled_reason, ActionState, RowAction};
use super::super::super::rows::{HostLogic, RuleRow};
use super::super::hit_bar;
use super::super::{enable_control, shielded};
use super::model::{condition, FlowCondition, NodeMark};
use crate::i18n::rules::list as tr;
use crate::ui::components::hint;
use crate::ui::widgets::chips::{chip_list, text_chip_list};
use crate::ui::widgets::pill::{action_pill, tag_pill, TagTone};
use crate::ui::ProxyFiterApp;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, Disableable, IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::Move;

/// Chips per condition segment before folding into 「+N」.
const CONDITION_CHIPS: usize = 4;

pub(super) fn card(
    row: &RuleRow,
    mark: NodeMark,
    state: ActionState,
    selected: bool,
    cx: &Context<ProxyFiterApp>,
) -> Div {
    let theme = cx.theme().clone();
    let cond = condition(row);
    v_flex()
        .flex_1()
        .min_w_0()
        .rounded(px(10.))
        .border_1()
        .border_color(if selected { theme.link } else { theme.border })
        .bg(if selected {
            theme.link.opacity(0.06)
        } else {
            theme.secondary
        })
        .child(head(row, mark, state, cx))
        .child(condition_line(row, &cond, cx))
        .child(action_line(row, cx))
}

/// Name + state pills on the left, enable switch and the five icon ops on
/// the right. The ops cluster is `shielded` like every other row style.
fn head(row: &RuleRow, mark: NodeMark, state: ActionState, cx: &Context<ProxyFiterApp>) -> Div {
    h_flex()
        .items_center()
        .gap_2()
        .px_3()
        .pt_2()
        .pb_1()
        .child(
            h_flex()
                .items_center()
                .gap_1()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .font_semibold()
                        .truncate()
                        .child(row.name.clone()),
                )
                .when(!row.enabled, |r| {
                    r.child(tag_pill(tr::disabled(), TagTone::Neutral, cx))
                })
                .when(mark == NodeMark::Hit, |r| {
                    r.child(tag_pill(tr::hits(), TagTone::Accent, cx))
                })
                .child(tag_pill(
                    crate::i18n::rules::priority_badge(row.priority),
                    TagTone::Neutral,
                    cx,
                ))
                .when_some(row.shadowed_by, |r, pos| {
                    r.child(tag_pill(
                        crate::i18n::rules::shadowed_badge(pos),
                        TagTone::Warning,
                        cx,
                    ))
                }),
        )
        .child(enable_control(row, cx))
        .child(ops(row, state, cx))
}

/// 「当 [apps] 访问 [hosts] 的 [ports] 端口（proto）时」 with real chips;
/// missing segments drop out entirely and 「所有连接」 stays plain text.
fn condition_line(row: &RuleRow, cond: &FlowCondition, cx: &Context<ProxyFiterApp>) -> Div {
    if cond.all {
        return div().px_3().pt_1().child(hint(cond.text.clone(), cx));
    }
    let muted = |text: String| {
        div()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(text)
    };
    let mut line = h_flex()
        .items_center()
        .gap_1()
        .flex_wrap()
        .px_3()
        .pt_1()
        .child(muted(tr::when().to_owned()));
    if !cond.apps.is_empty() {
        line = line
            .child(text_chip_list(&cond.apps, CONDITION_CHIPS, cx))
            .child(muted(cond.app_connector.trim_start().to_owned()));
    }
    if !cond.hosts.is_empty() {
        line = line
            .when(row.host_logic == HostLogic::Or, |l| {
                l.child(muted(tr::or().to_owned()))
            })
            .child(chip_list(&row.hosts, CONDITION_CHIPS, cx))
            .when(!cond.host_connector.is_empty(), |l| {
                l.child(muted(cond.host_connector.trim_start().to_owned()))
            });
    }
    if !cond.ports.is_empty() {
        line = line
            .child(text_chip_list(&cond.ports, CONDITION_CHIPS, cx))
            .child(muted(tr::port().to_owned()));
    }
    line.child(muted(cond.proto.clone()))
        .child(muted(tr::then().to_owned()))
        .when(cond.needs_all, |l| {
            l.child(tag_pill(tr::all_of(), TagTone::Warning, cx))
        })
}

/// `→` then the action pills — TCP/UDP splits sit side by side — plus the
/// nic tag and the hit count with its thin bar on the right.
fn action_line(row: &RuleRow, cx: &Context<ProxyFiterApp>) -> Div {
    let mut line = h_flex()
        .items_center()
        .gap_2()
        .flex_wrap()
        .px_3()
        .pt_1()
        .pb_2()
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child("→"),
        );
    match (&row.action.udp_label, row.action.udp_kind) {
        (Some(udp), Some(kind)) => {
            let udp_text = udp.strip_prefix("UDP: ").unwrap_or(udp);
            line = line
                .child(action_pill(
                    row.action.kind,
                    format!("TCP → {}", row.action.label),
                    cx,
                ))
                .child(action_pill(kind, format!("UDP → {udp_text}"), cx));
        }
        _ => {
            line = line.child(action_pill(row.action.kind, row.action.label.clone(), cx));
        }
    }
    line.when_some(row.action.nic_label.as_ref(), |l, nic| {
        l.child(tag_pill(tr::via(nic), TagTone::Neutral, cx))
    })
    .child(div().flex_1())
    .child(
        h_flex()
            .items_center()
            .gap_2()
            .child(hint(tr::hit_count(row.hit_count), cx))
            .child(div().w(px(72.)).child(hit_bar(row.hit_ratio, cx))),
    )
}

/// 编辑 / 克隆 / ▲ / ▼ / 移除 as icon buttons; the whole strip is shielded
/// so a press never reaches the card's select handler.
fn ops(row: &RuleRow, state: ActionState, cx: &Context<ProxyFiterApp>) -> Div {
    let arrow =
        |key: &'static str, icon: IconName, action: RowAction, how: Move, tip: &'static str| {
            let reason = disabled_reason(&state, action);
            let rid = row.id.clone();
            let name = row.name.clone();
            Button::new(format!("flow-{key}-{}", row.id))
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
            .child(actions::edit_rule_icon(&row.id, &row.name, "flow", cx))
            .child(actions::clone_rule_icon(&row.id, &row.name, "flow", cx))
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
            ))
            .child(actions::remove_rule_icon(&row.id, &row.name, "flow", cx)),
    )
}
