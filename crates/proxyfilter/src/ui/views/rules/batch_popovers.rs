//! Non-modal floating popovers for batch group assignment (including creating
//! new group names), batch tag editing (add/remove), and group header
//! rename/dissolve. All dismiss immediately on outside click or `Esc`.
use super::{filter, screen::RulePopover};
use crate::i18n::rules as tr;
use crate::ui::fields::Field;
use crate::ui::tokens::{BODY, CAPTION};
use crate::ui::widgets::control::{input, ControlExt};
use crate::ui::widgets::prose::prose;
use crate::ui::ProxyFilterApp;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::theme::ActiveTheme;
use gpui_kit::component::{h_flex, v_flex, Disableable, StyledExt};
use gpui_kit::*;
use proxyfilter_core::model::{parse_tags, valid_group};

pub(super) struct GroupState {
    pub(super) name: Field,
    _sub: Subscription,
}

impl GroupState {
    pub(super) fn refresh_language(&self, window: &mut Window, cx: &mut App) {
        self.name.refresh(window, cx);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TagMode {
    Add,
    Remove,
}

pub(super) struct TagsState {
    pub(super) mode: TagMode,
    pub(super) text: Field,
    _sub: Subscription,
}

impl TagsState {
    pub(super) fn refresh_language(&self, window: &mut Window, cx: &mut App) {
        self.text.refresh(window, cx);
    }
}

pub(super) struct ManageState {
    pub(super) header_ix: usize,
    pub(super) old_name: String,
    pub(super) new_name: Field,
    _sub: Subscription,
}

impl ManageState {
    pub(super) fn refresh_language(&self, window: &mut Window, cx: &mut App) {
        self.new_name.refresh(window, cx);
    }
}

fn watch(field: &Field, cx: &mut Context<ProxyFilterApp>) -> Subscription {
    let entity = field.entity();
    cx.subscribe(
        &entity,
        |_, _, event: &gpui_kit::component::input::InputEvent, cx| {
            if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                cx.notify();
            }
        },
    )
}

/// These popovers grow with the window too.
fn popover_width(app: &ProxyFilterApp, base: f32) -> Pixels {
    px((app.desk.view.0 * 0.24).clamp(base, base * 1.5).floor())
}

pub(super) fn batch_group_trigger(
    app: &ProxyFilterApp,
    trigger: Button,
    disabled: bool,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    if disabled {
        return div().flex_shrink_0().child(trigger);
    }
    let is_open = matches!(&app.rule_screen.popover, Some(RulePopover::BatchGroup(_)));
    let entity = cx.entity().downgrade();
    let change_entity = entity.clone();
    div().flex_shrink_0().child(
        Popover::new("rule-batch-group-popover")
            .anchor(Anchor::TopLeft)
            .offset(px(4.))
            .overlay_closable(true)
            .open(is_open)
            .p_2p5()
            .w(popover_width(app, 300.))
            .trigger(trigger)
            .on_open_change(move |open, window, cx| {
                let _ = change_entity.update(cx, |this, cx| {
                    if *open {
                        let name = Field::new("", tr::batch_group_placeholder, window, cx);
                        let sub = watch(&name, cx);
                        this.rule_screen.popover =
                            Some(RulePopover::BatchGroup(GroupState { name, _sub: sub }));
                    } else if matches!(this.rule_screen.popover, Some(RulePopover::BatchGroup(_))) {
                        this.rule_screen.popover = None;
                    }
                    cx.notify();
                });
            })
            .content(move |_, _, cx| {
                let e = entity.clone();
                e.read_with(cx, |app, cx| render_batch_group(app, e.clone(), cx))
                    .ok()
                    .flatten()
                    .unwrap_or_else(div)
                    .into_any_element()
            }),
    )
}

fn render_batch_group(
    app: &ProxyFilterApp,
    entity: WeakEntity<ProxyFilterApp>,
    cx: &App,
) -> Option<Div> {
    let RulePopover::BatchGroup(state) = app.rule_screen.popover.as_ref()? else {
        return None;
    };
    let theme = cx.theme().clone();
    let raw = state.name.text(cx);
    let trimmed = raw.trim();
    let valid = !trimmed.is_empty() && valid_group(trimmed);
    let invalid = !trimmed.is_empty() && !valid;
    let groups = filter::existing_groups(&app.core.config.read().rules);

    let mut panel = v_flex()
        .w_full()
        .gap_2()
        .child(
            div()
                .text_size(BODY)
                .font_semibold()
                .child(tr::batch_move_group()),
        )
        .child(input(&state.name.entity(), tr::batch_group_placeholder()));
    if invalid {
        panel = panel.child(
            div()
                .text_size(CAPTION)
                .text_color(theme.danger)
                .child(tr::batch_group_invalid()),
        );
    }
    if !groups.is_empty() {
        let mut chips = h_flex().gap_1().flex_wrap();
        for g in groups {
            let active = trimmed == g;
            let fill = g.clone();
            let e = entity.clone();
            let mut btn = Button::new(format!("bg-chip-{g}"));
            if active {
                btn = btn.primary();
            }
            chips = chips.child(btn.text_label(g).on_click(move |_, window, cx| {
                let fill = fill.clone();
                let _ = e.update(cx, |this, cx| {
                    if let Some(RulePopover::BatchGroup(s)) = &mut this.rule_screen.popover {
                        s.name.set_text(&fill, window, cx);
                    }
                    cx.notify();
                });
            }));
        }
        panel = panel.child(chips);
    }
    let clear_e = entity.clone();
    let confirm_e = entity;
    panel
        .child(
            h_flex()
                .pt_1()
                .border_t_1()
                .border_color(theme.border)
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    Button::new("bg-clear")
                        .ghost()
                        .text_label(tr::batch_clear_group())
                        .on_click(move |_, window, cx| {
                            let _ = clear_e.update(cx, |this, cx| {
                                this.rule_screen.popover = None;
                                this.batch_set_group(None, window, cx);
                            });
                        }),
                )
                .child(
                    Button::new("bg-confirm")
                        .primary()
                        .text_label(tr::popover_confirm())
                        .disabled(!valid)
                        .on_click(move |_, window, cx| {
                            let _ = confirm_e.update(cx, |this, cx| {
                                let name = match &this.rule_screen.popover {
                                    Some(RulePopover::BatchGroup(s)) => {
                                        s.name.text(cx).trim().to_owned()
                                    }
                                    _ => return,
                                };
                                if !valid_group(&name) {
                                    return;
                                }
                                this.rule_screen.popover = None;
                                this.batch_set_group(Some(name), window, cx);
                            });
                        }),
                ),
        )
        .into()
}

pub(super) fn batch_tags_trigger(
    app: &ProxyFilterApp,
    trigger: Button,
    disabled: bool,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    if disabled {
        return div().flex_shrink_0().child(trigger);
    }
    let is_open = matches!(&app.rule_screen.popover, Some(RulePopover::BatchTags(_)));
    let entity = cx.entity().downgrade();
    let change_entity = entity.clone();
    div().flex_shrink_0().child(
        Popover::new("rule-batch-tags-popover")
            .anchor(Anchor::TopLeft)
            .offset(px(4.))
            .overlay_closable(true)
            .open(is_open)
            .p_2p5()
            .w(popover_width(app, 300.))
            .trigger(trigger)
            .on_open_change(move |open, window, cx| {
                let _ = change_entity.update(cx, |this, cx| {
                    if *open {
                        let text = Field::new("", tr::batch_tags_placeholder, window, cx);
                        let sub = watch(&text, cx);
                        this.rule_screen.popover = Some(RulePopover::BatchTags(TagsState {
                            mode: TagMode::Add,
                            text,
                            _sub: sub,
                        }));
                    } else if matches!(this.rule_screen.popover, Some(RulePopover::BatchTags(_))) {
                        this.rule_screen.popover = None;
                    }
                    cx.notify();
                });
            })
            .content(move |_, _, cx| {
                let e = entity.clone();
                e.read_with(cx, |app, cx| render_batch_tags(app, e.clone(), cx))
                    .ok()
                    .flatten()
                    .unwrap_or_else(div)
                    .into_any_element()
            }),
    )
}

fn render_batch_tags(
    app: &ProxyFilterApp,
    entity: WeakEntity<ProxyFilterApp>,
    cx: &App,
) -> Option<Div> {
    let RulePopover::BatchTags(state) = app.rule_screen.popover.as_ref()? else {
        return None;
    };
    let theme = cx.theme().clone();
    let mode = state.mode;
    let parsed = parse_tags(&state.text.text(cx));
    let (_, existing) = filter::tag_counts(&app.core.config.read().rules);
    let mode_e = entity.clone();
    let mode_options = [
        (TagMode::Add, tr::batch_tags_add()),
        (TagMode::Remove, tr::batch_tags_remove()),
    ];
    let mode_switch = h_flex()
        .gap_1()
        .children(mode_options.into_iter().map(|(m, label)| {
            let e = mode_e.clone();
            let mut b = Button::new(if m == TagMode::Add {
                "bt-mode-add"
            } else {
                "bt-mode-remove"
            });
            if mode == m {
                b = b.primary();
            }
            b.text_label(label).on_click(move |_, _, cx| {
                let _ = e.update(cx, |this, cx| {
                    if let Some(RulePopover::BatchTags(s)) = &mut this.rule_screen.popover {
                        s.mode = m;
                    }
                    cx.notify();
                });
            })
        }));

    let mut panel = v_flex()
        .w_full()
        .gap_2()
        .child(mode_switch)
        .child(input(&state.text.entity(), tr::batch_tags_placeholder()));

    if !existing.is_empty() {
        let mut chips = h_flex().gap_1().flex_wrap();
        for (tag, _) in existing {
            let active = parsed.iter().any(|t| t.eq_ignore_ascii_case(&tag));
            let picked = tag.clone();
            let e = entity.clone();
            let mut btn = Button::new(format!("bt-chip-{tag}"));
            if active {
                btn = btn.primary();
            }
            chips = chips.child(btn.text_label(tag).on_click(move |_, window, cx| {
                let picked = picked.clone();
                let _ = e.update(cx, |this, cx| {
                    if let Some(RulePopover::BatchTags(s)) = &mut this.rule_screen.popover {
                        let mut cur = parse_tags(&s.text.text(cx));
                        if let Some(pos) = cur.iter().position(|t| t.eq_ignore_ascii_case(&picked))
                        {
                            cur.remove(pos);
                        } else {
                            cur.push(picked);
                        }
                        s.text.set_text(cur.join("; "), window, cx);
                    }
                    cx.notify();
                });
            }));
        }
        panel = panel.child(chips);
    }

    let confirm_e = entity;
    panel
        .child(
            h_flex()
                .pt_1()
                .border_t_1()
                .border_color(theme.border)
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(CAPTION)
                        .text_color(theme.muted_foreground)
                        .child(prose(tr::popover_hint())),
                )
                .child(
                    Button::new("bt-confirm")
                        .primary()
                        .text_label(tr::popover_confirm())
                        .disabled(parsed.is_empty())
                        .on_click(move |_, window, cx| {
                            let _ = confirm_e.update(cx, |this, cx| {
                                let (mode, tags) = match &this.rule_screen.popover {
                                    Some(RulePopover::BatchTags(s)) => {
                                        (s.mode, parse_tags(&s.text.text(cx)))
                                    }
                                    _ => return,
                                };
                                if tags.is_empty() {
                                    return;
                                }
                                this.rule_screen.popover = None;
                                let (add, remove) = match mode {
                                    TagMode::Add => (tags, Vec::new()),
                                    TagMode::Remove => (Vec::new(), tags),
                                };
                                this.batch_edit_tags(add, remove, window, cx);
                            });
                        }),
                ),
        )
        .into()
}

pub(super) fn group_manage_trigger(
    app: &ProxyFilterApp,
    header_ix: usize,
    group_name: String,
    trigger: Button,
    disabled: bool,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    if disabled {
        return div().flex_shrink_0().child(trigger);
    }
    let is_open = matches!(
        &app.rule_screen.popover,
        Some(RulePopover::GroupManage(s)) if s.header_ix == header_ix && s.old_name == group_name
    );
    let entity = cx.entity().downgrade();
    let change_entity = entity.clone();
    let open_name = group_name.clone();
    let id = format!("grp-manage-pop-{header_ix}-{group_name}");
    div().flex_shrink_0().child(
        Popover::new(id)
            .anchor(Anchor::TopRight)
            .offset(px(4.))
            .overlay_closable(true)
            .open(is_open)
            .p_2p5()
            .w(popover_width(app, 290.))
            .trigger(trigger)
            .on_open_change(move |open, window, cx| {
                let open_name = open_name.clone();
                let _ = change_entity.update(cx, |this, cx| {
                    if *open {
                        let new_name = Field::new(&open_name, tr::batch_group_placeholder, window, cx);
                        let sub = watch(&new_name, cx);
                        this.rule_screen.popover = Some(RulePopover::GroupManage(ManageState {
                            header_ix,
                            old_name: open_name,
                            new_name,
                            _sub: sub,
                        }));
                    } else if matches!(
                        &this.rule_screen.popover,
                        Some(RulePopover::GroupManage(s)) if s.header_ix == header_ix && s.old_name == open_name
                    ) {
                        this.rule_screen.popover = None;
                    }
                    cx.notify();
                });
            })
            .content(move |_, _, cx| {
                let e = entity.clone();
                e.read_with(cx, |app, cx| render_group_manage(app, e.clone(), cx))
                    .ok()
                    .flatten()
                    .unwrap_or_else(div)
                    .into_any_element()
            }),
    )
}

fn render_group_manage(
    app: &ProxyFilterApp,
    entity: WeakEntity<ProxyFilterApp>,
    cx: &App,
) -> Option<Div> {
    let RulePopover::GroupManage(state) = app.rule_screen.popover.as_ref()? else {
        return None;
    };
    let theme = cx.theme().clone();
    let raw = state.new_name.text(cx);
    let trimmed = raw.trim();
    let valid = !trimmed.is_empty() && valid_group(trimmed) && trimmed != state.old_name;
    let invalid = !trimmed.is_empty() && !valid_group(trimmed);
    let old_for_dissolve = state.old_name.clone();
    let dissolve_e = entity.clone();
    let confirm_e = entity;
    let mut panel = v_flex()
        .w_full()
        .gap_2()
        .child(
            v_flex()
                .gap_0p5()
                .child(
                    div()
                        .text_size(BODY)
                        .font_semibold()
                        .child(tr::group_rename()),
                )
                .child(
                    div()
                        .text_size(CAPTION)
                        .text_color(theme.muted_foreground)
                        .child(prose(tr::group_rename_hint())),
                ),
        )
        .child(input(
            &state.new_name.entity(),
            tr::batch_group_placeholder(),
        ));
    if invalid {
        panel = panel.child(
            div()
                .text_size(CAPTION)
                .text_color(theme.danger)
                .child(tr::batch_group_invalid()),
        );
    }
    panel
        .child(
            h_flex()
                .pt_1()
                .border_t_1()
                .border_color(theme.border)
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    Button::new("gm-dissolve")
                        .ghost()
                        .text_label(tr::group_dissolve())
                        .on_click(move |_, window, cx| {
                            let group_name = old_for_dissolve.clone();
                            let _ = dissolve_e.update(cx, |this, cx| {
                                this.rule_screen.popover = None;
                                this.dissolve_rule_group(&group_name, window, cx);
                            });
                        }),
                )
                .child(
                    Button::new("gm-confirm")
                        .primary()
                        .text_label(tr::popover_confirm())
                        .disabled(!valid)
                        .on_click(move |_, window, cx| {
                            let _ = confirm_e.update(cx, |this, cx| {
                                let (old_name, new_name) = match &this.rule_screen.popover {
                                    Some(RulePopover::GroupManage(s)) => {
                                        (s.old_name.clone(), s.new_name.text(cx).trim().to_owned())
                                    }
                                    _ => return,
                                };
                                this.rule_screen.popover = None;
                                this.rename_rule_group(&old_name, &new_name, window, cx);
                            });
                        }),
                ),
        )
        .into()
}
