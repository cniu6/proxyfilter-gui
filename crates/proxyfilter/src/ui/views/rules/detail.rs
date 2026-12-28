//! Details of the selected rule, beside the list or below it: full condition
//! chips plus edit, clone and remove. With the details turned off the toolbar
//! carries those instead. Buttons come from `actions.rs`, never duplicated.
use super::nav_state::{ActionState, DEFAULT_RULE_ID};
use super::rows::{self, HostLogic, RuleRow};
use super::{action_popover, actions, nav_state};
use crate::i18n::rules::{actions as a_tr, list as tr};
use crate::ui::components::{card, hint};
use crate::ui::tokens::{BODY, CAPTION};
use crate::ui::widgets::chips::{app_chip_list, chip_list, text_chip_list};
use crate::ui::widgets::pill::{tag_pill, TagTone};
use crate::ui::ProxyFilterApp;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, IconName, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::TransportProtocol;

/// The selected rule's details show, unless the user turned them off.
pub(super) fn wanted(app: &ProxyFilterApp) -> bool {
    app.desk.details && app.rule_screen.selected.is_some()
}

pub(super) fn render(app: &ProxyFilterApp, rows: &[RuleRow], cx: &Context<ProxyFilterApp>) -> Div {
    if app.rule_screen.selected.as_deref() == Some(DEFAULT_RULE_ID) {
        let row_pos = rows
            .iter()
            .find(|r| r.is_default)
            .map(|r| r.position)
            .unwrap_or_else(|| app.core.config.read().rules.len() + 1);
        let default_hits = app.core.rule_engine.default_hit_count();
        let (kind, label, enabled) = {
            let cfg = app.core.config.read();
            let (k, l) = rows::describe_action_with_groups(
                &cfg.default_action,
                &cfg.proxies,
                &cfg.proxy_groups,
                &cfg.proxy_chains,
            );
            (k, l, cfg.default_rule_enabled)
        };
        let cond_line = |label: &'static str| {
            h_flex()
                .items_start()
                .gap_2()
                .child(
                    div()
                        .w(px(74.))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(CAPTION)
                        .text_color(cx.theme().muted_foreground)
                        .child(label),
                )
                .child(hint(tr::any(), cx))
        };
        return card(cx)
            .gap_2()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        v_flex()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(tag_pill(tr::default(), TagTone::Neutral, cx))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .text_size(BODY)
                                            .font_semibold()
                                            .truncate()
                                            .child(tr::rule_position(
                                                row_pos,
                                                tr::default_rule_title(),
                                            )),
                                    ),
                            )
                            .child(hint(
                                format!(
                                    "{} · {}",
                                    tr::rule_state_summary(
                                        tr::all_protocols(),
                                        if enabled {
                                            tr::enabled()
                                        } else {
                                            tr::disabled()
                                        },
                                        default_hits,
                                    ),
                                    tr::default_immutable()
                                ),
                                cx,
                            )),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .child(actions::edit_default_action(cx))
                            .child(close_button(cx)),
                    ),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(cond_line(tr::application()))
                    .child(cond_line(tr::host()))
                    .child(cond_line(tr::port())),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(tag_pill(tr::all(), TagTone::Neutral, cx))
                    .child(action_popover::pill_trigger(
                        app,
                        "detail-default-action-btn",
                        kind,
                        label,
                        tr::click_change_action(),
                        action_popover::PopoverSlot::Detail,
                        action_popover::PopoverTarget::Default,
                        app.rule.is_some(),
                        cx,
                    )),
            );
    }
    let Some(row) = rows
        .iter()
        .find(|r| app.rule_screen.selected.as_deref() == Some(r.id.as_str()))
    else {
        return div();
    };
    let search = app.rule_screen.search.text(cx);
    let state = ActionState::for_selection(
        app,
        Some(row.position.saturating_sub(1)),
        app.core.config.read().rules.len() + 1,
        &search,
    );
    let mut panel = card(cx).gap_2();
    panel = panel.child(
        h_flex()
            .items_center()
            .justify_between()
            .gap_2()
            .flex_wrap()
            .child(
                v_flex()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .flex_wrap()
                            .child(
                                div()
                                    .min_w_0()
                                    .text_size(BODY)
                                    .font_semibold()
                                    .truncate()
                                    .child(tr::rule_position(row.position, &row.name)),
                            )
                            .when_some(row.group.clone(), |h, group| {
                                h.child(tag_pill(group, TagTone::Accent, cx))
                            })
                            .children(
                                row.tags
                                    .iter()
                                    .map(|tag| tag_pill(tag.clone(), TagTone::Neutral, cx)),
                            ),
                    )
                    .child(
                        hint(
                            tr::rule_state_summary(
                                proto_label(row.protocol),
                                if row.enabled {
                                    tr::enabled()
                                } else {
                                    tr::disabled()
                                },
                                row.hit_count,
                            ),
                            cx,
                        )
                        .truncate(),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_1()
                    .child(if app.rule.is_some() {
                        hint(tr::editing(), cx)
                    } else {
                        row_actions(&state, &row.id, cx)
                    })
                    .child(close_button(cx)),
            ),
    );
    panel = panel.child(chips(row, cx));
    panel = panel.child(action_line(app, row, cx));
    panel
}

/// Hide the detail bar so the list gets its full height back.
fn close_button(cx: &Context<ProxyFilterApp>) -> Button {
    Button::new("rule-detail-close")
        .ghost()
        .icon(IconName::Close)
        .accessibility_label(crate::i18n::common::close())
        .tooltip(crate::i18n::common::close())
        .on_click(cx.listener(|this, _, _, cx| {
            this.rule_screen.selected = None;
            cx.notify();
        }))
}

fn proto_label(proto: TransportProtocol) -> &'static str {
    if proto == TransportProtocol::Any {
        tr::all_protocols()
    } else {
        proto.label()
    }
}

/// Full, unfolded condition lists: the detail bar is where everything shows.
fn chips(row: &RuleRow, cx: &Context<ProxyFilterApp>) -> Div {
    let line = |label: &'static str, chips: Div| {
        h_flex()
            .items_start()
            .gap_2()
            .child(
                div()
                    .w(px(74.))
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(CAPTION)
                    .text_color(cx.theme().muted_foreground)
                    .child(label),
            )
            .child(div().flex_1().min_w_0().child(chips))
    };
    let apps = if row.apps.is_empty() {
        hint(tr::any(), cx)
    } else {
        app_chip_list(&row.apps, usize::MAX, cx)
    };
    let hosts = if row.host_logic == HostLogic::None {
        hint(tr::any(), cx)
    } else {
        let mut h = h_flex().items_center().gap_1().flex_wrap();
        match row.host_logic {
            HostLogic::Or => {
                h = h.child(
                    div()
                        .text_size(CAPTION)
                        .text_color(cx.theme().muted_foreground)
                        .child(tr::or()),
                );
            }
            HostLogic::And => {
                h = h.child(tag_pill(tr::all_of(), TagTone::Warning, cx));
            }
            _ => {}
        }
        h.child(chip_list(&row.hosts, usize::MAX, cx))
    };
    let ports = if row.ports.is_empty() {
        hint(tr::any(), cx)
    } else {
        text_chip_list(&row.ports, usize::MAX, cx)
    };
    v_flex()
        .gap_1()
        .child(line(tr::application(), apps))
        .child(line(tr::host(), hosts))
        .child(line(tr::port(), ports))
}

fn action_line(app: &ProxyFilterApp, row: &RuleRow, cx: &Context<ProxyFilterApp>) -> Div {
    let mut line = h_flex()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(action_popover::pill_trigger(
            app,
            format!("detail-action-btn-{}", row.id),
            row.action.kind,
            row.action.label.clone(),
            tr::click_change_action(),
            action_popover::PopoverSlot::Detail,
            action_popover::PopoverTarget::Rule(row.id.clone()),
            app.rule.is_some(),
            cx,
        ));
    if let Some(nic) = &row.action.nic_label {
        line = line.child(tag_pill(tr::via(nic), TagTone::Neutral, cx));
    }
    if let Some(udp) = &row.action.udp_label {
        let udp_kind = row.action.udp_kind.unwrap_or(row.action.kind);
        line = line.child(action_popover::pill_trigger(
            app,
            format!("detail-udp-btn-{}", row.id),
            udp_kind,
            udp.clone(),
            tr::click_change_action(),
            action_popover::PopoverSlot::Detail,
            action_popover::PopoverTarget::RuleUdp(row.id.clone()),
            app.rule.is_some(),
            cx,
        ));
    }
    if row.action.kind == rows::ActionKind::DirectNic {
        if let Some(chip) = super::independent::chip(&row.id, &app.independent_statuses, cx) {
            line = line.child(chip);
        }
    }
    line
}

/// Edit/clone/remove for the selected rule — the same builders the toolbar
/// uses, disabled through the shared `nav_state` reasons.
fn row_actions(state: &ActionState, id: &str, cx: &Context<ProxyFilterApp>) -> Div {
    let mut row = h_flex().items_center().gap_1();
    for (label, action) in [
        (a_tr::edit(), nav_state::RowAction::Edit),
        (a_tr::clone(), nav_state::RowAction::Clone),
        (a_tr::remove(), nav_state::RowAction::Remove),
    ] {
        let reason = nav_state::disabled_reason(state, action);
        row = match reason {
            None => {
                let button = match action {
                    nav_state::RowAction::Edit => actions::edit_rule_button(id, "dt", cx),
                    nav_state::RowAction::Clone => actions::clone_rule_button(id, "dt", cx),
                    _ => actions::remove_rule_button(id, "dt", cx),
                };
                row.child(button)
            }
            Some(reason) => row.child(actions::disabled_rule_button(label, "dt", reason)),
        };
    }
    row
}
