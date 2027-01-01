//! Details of the selected rule, beside the list or below it: full condition
//! chips plus edit, clone and remove. With the details turned off the toolbar
//! carries those instead. Buttons come from `actions.rs`, never duplicated.
mod quick;
mod target_card;

use super::nav_state::{ActionState, DEFAULT_RULE_ID};
use super::rows::{self, HostLogic, RuleRow};
use super::{action_popover, actions, nav_state, InlineFields};
use crate::i18n::rule_editor as re_tr;
use crate::i18n::rules::{actions as a_tr, list as tr};
use crate::ui::components::{card, hint};
use crate::ui::tokens::{BODY, CAPTION};
use crate::ui::widgets::chips::{app_chip_list, chip_list, text_chip_list};
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::pill::{tag_pill, TagTone};
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, Disableable, IconName, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::TransportProtocol;

/// Whether the details on screen are the open draft's.
pub(super) fn editing_inline(app: &ProxyFilterApp) -> bool {
    let shown = app.rule_screen.selected.as_deref();
    app.rule_screen.inline.is_some()
        && wanted(app)
        && app
            .rule
            .as_ref()
            .is_some_and(|draft| draft.original_id() == shown)
}

/// The selected rule's details show, unless the user turned them off.
pub(super) fn wanted(app: &ProxyFilterApp) -> bool {
    app.desk.details && app.rule_screen.selected.is_some()
}

/// `wide`: the details sit under the list, so the conditions and the action
/// share one row and leave the height to the table.
pub(super) fn render(
    app: &ProxyFilterApp,
    rows: &[RuleRow],
    wide: bool,
    cx: &Context<ProxyFilterApp>,
) -> Div {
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
                        .when(!wide, |label| label.w(px(74.)))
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
                div()
                    .flex()
                    .when(!wide, |conditions| conditions.flex_col().gap_1())
                    .when(wide, |conditions| conditions.gap_6().flex_wrap())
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
                        app.rules_locked(cx),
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
        cx,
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
                    .when(!wide, |h| {
                        h.child(quick::enable_switch(row, app.rules_locked(cx), cx))
                    })
                    .child(if app.rules_locked(cx) || editing_inline(app) {
                        hint(tr::editing(), cx)
                    } else {
                        row_actions(&state, &row.id, cx)
                    })
                    .child(close_button(cx)),
            ),
    );
    if !wide {
        if let Some(pos) = row.shadowed_by {
            panel = panel.child(
                div()
                    .text_size(CAPTION)
                    .text_color(cx.theme().warning)
                    .child(crate::i18n::rules::detail_shadow_note(pos)),
            );
        }
        panel = panel.child(quick::section(app, row, &state, app.rules_locked(cx), cx));
        panel = panel.child(
            div()
                .pt_1()
                .border_t_1()
                .border_color(cx.theme().border)
                .text_size(CAPTION)
                .text_color(cx.theme().muted_foreground)
                .child(crate::i18n::rules::detail_conditions()),
        );
    }
    panel = panel.child(chips(app, row, wide, cx));
    if !wide {
        if let Some(card) = target_card::nic_card(app, row, app.rules_locked(cx), cx) {
            panel = panel.child(card);
        }
        if let Some(card) = target_card::proxy_card(app, row, cx) {
            panel = panel.child(card);
        }
    }
    if editing_inline(app) {
        panel = panel.child(inline_footer(app, cx));
    }
    panel
}

/// Save or drop what was typed into the details.
fn inline_footer(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    let reminded = app.rule_screen.reminders != app.rule_screen.reminders_seen;
    let changed = app.rule_holds_work(cx);
    if reminded && changed {
        return div().child(super::draft_bar::in_editor(app, cx));
    }
    h_flex()
        .gap_2()
        .items_center()
        .flex_wrap()
        .child(
            Button::new("inline-rule-save")
                .primary()
                .text_label(re_tr::save_apply())
                .disabled(!changed)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.save_rule(window, cx);
                    cx.notify();
                })),
        )
        .child(
            Button::new("inline-rule-cancel")
                .text_label(crate::i18n::common::cancel())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.request_close_rule_editor(cx);
                })),
        )
        .child(
            Button::new("inline-rule-full")
                .ghost()
                .text_label(tr::full_editor())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.resume_rule_editor(cx);
                })),
        )
}

/// Hide the detail bar so the list gets its full height back.
fn close_button(cx: &Context<ProxyFilterApp>) -> Button {
    Button::new("rule-detail-close")
        .ghost()
        .icon(IconName::Close)
        .accessibility_label(crate::i18n::common::close())
        .tooltip(crate::i18n::common::close())
        .on_click(cx.listener(|this, _, _, cx| {
            if this.rule_screen.inline.is_some() {
                // Unsaved conditions are asked about before the details go.
                let changed = this.rule_holds_work(cx);
                this.request_close_rule_editor(cx);
                if changed {
                    return;
                }
            }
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
/// Each one opens in place for editing.
fn chips(app: &ProxyFilterApp, row: &RuleRow, wide: bool, cx: &Context<ProxyFilterApp>) -> Div {
    let draft = app.rule.as_ref().filter(|_| editing_inline(app));
    let open = app
        .rule_screen
        .inline
        .filter(|_| draft.is_some())
        .unwrap_or_default();
    let locked = app.rules_locked(cx) && draft.is_none();
    let caption = |label: &'static str| {
        div()
            .flex_shrink_0()
            .whitespace_nowrap()
            .text_size(CAPTION)
            .text_color(cx.theme().muted_foreground)
            .child(label)
    };
    let line =
        |label: &'static str, chips: Div, button: &'static str, field: fn(&mut InlineFields)| {
            let id = row.id.clone();
            let pen = Button::new(button)
                .dense()
                .ghost()
                .icon(AssetIcon::SquarePen)
                .accessibility_label(format!("{} {label}", a_tr::edit()))
                .tooltip(a_tr::edit())
                .disabled(locked)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.edit_rule_inline(&id, field, window, cx);
                }));
            if wide {
                v_flex()
                    .flex_1()
                    .min_w(px(150.))
                    .gap_1()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .child(caption(label))
                            .child(pen),
                    )
                    .child(chips)
            } else {
                h_flex()
                    .items_start()
                    .gap_2()
                    .child(caption(label).w(px(74.)))
                    .child(div().flex_1().min_w_0().child(chips))
                    .child(pen)
            }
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
    // An open field takes a whole line of its own.
    let editor = |fields: Div| div().w_full().child(fields);
    let apps_section = match draft {
        Some(draft) if open.apps => editor(super::editor::apps::fields(draft, cx)),
        // Program chips are the widest: two fit side by side.
        _ => {
            let block = line(tr::application(), apps, "detail-edit-apps", |f| {
                f.apps = true
            })
            .when(wide, |block| block.min_w(px(300.)));
            if !wide && !locked {
                let id = row.id.clone();
                v_flex().gap_1().child(block).child(
                    h_flex().pl(px(82.)).child(
                        Button::new("detail-pick-apps")
                            .dense()
                            .ghost()
                            .icon(AssetIcon::Plus)
                            .text_label(crate::i18n::rules::detail_add_program())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.edit_rule_inline(&id, |f| f.apps = true, window, cx);
                                this.open_program_picker(
                                    super::proc_modal::ProcModalTarget::DraftApps,
                                    super::proc_modal::Source::Running,
                                    Vec::new(),
                                    window,
                                    cx,
                                );
                            })),
                    ),
                )
            } else {
                block
            }
        }
    };
    let apps = apps_section;
    let hosts = match draft {
        Some(draft) if open.hosts => editor(super::editor::hosts::fields(draft, cx)),
        _ => line(tr::host(), hosts, "detail-edit-hosts", |f| f.hosts = true),
    };
    let ports = match draft {
        Some(draft) if open.ports => editor(super::editor::ports::fields(draft, cx)),
        _ => line(tr::port(), ports, "detail-edit-ports", |f| f.ports = true),
    };
    let action = if wide {
        v_flex()
            .flex_1()
            .min_w(px(150.))
            .gap_1()
            // As tall as a caption with its edit button.
            .child(
                h_flex()
                    .h(px(24.))
                    .items_center()
                    .child(caption(tr::action())),
            )
            .child(action_line(app, row, false, cx))
    } else {
        v_flex()
            .gap_1p5()
            .pt_1()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(caption(crate::i18n::rules::detail_exit()))
            .child(action_line(app, row, true, cx))
    };
    div()
        .flex()
        .when(wide, |all| {
            all.items_start().flex_wrap().gap_x_4().gap_y_2()
        })
        .when(!wide, |all| {
            all.flex_col()
                .gap(px(if draft.is_some() { 10. } else { 4. }))
        })
        .child(apps)
        .child(hosts)
        .child(ports)
        .child(action)
}

fn action_line(
    app: &ProxyFilterApp,
    row: &RuleRow,
    show_udp_slot: bool,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let tcp_label = match (&row.action.kind, &row.action.nic_label) {
        (super::rows::ActionKind::DirectNic, Some(nic))
            if nic != crate::i18n::rules::select_adapter() =>
        {
            tr::nic_pill(nic)
        }
        _ => row.action.label.clone(),
    };
    let mut line = h_flex()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(action_popover::pill_trigger(
            app,
            format!("detail-action-btn-{}", row.id),
            row.action.kind,
            tcp_label,
            tr::click_change_action(),
            action_popover::PopoverSlot::Detail,
            action_popover::PopoverTarget::Rule(row.id.clone()),
            app.rules_locked(cx),
            cx,
        ));
    if let Some(nic) = &row.action.nic_label {
        if row.action.kind != super::rows::ActionKind::DirectNic {
            line = line.child(tag_pill(tr::via(nic), TagTone::Neutral, cx));
        }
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
            app.rules_locked(cx),
            cx,
        ));
    } else if show_udp_slot && !row.is_default && row.protocol == TransportProtocol::Any {
        line = line.child(
            h_flex()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .text_size(CAPTION)
                        .text_color(cx.theme().muted_foreground)
                        .child(crate::i18n::rules::detail_udp_override()),
                )
                .child(action_popover::pill_trigger(
                    app,
                    format!("detail-udp-btn-{}", row.id),
                    row.action.kind,
                    crate::i18n::rules::popover_follow_tcp().to_owned(),
                    tr::click_change_action(),
                    action_popover::PopoverSlot::Detail,
                    action_popover::PopoverTarget::RuleUdp(row.id.clone()),
                    app.rules_locked(cx),
                    cx,
                )),
        );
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
