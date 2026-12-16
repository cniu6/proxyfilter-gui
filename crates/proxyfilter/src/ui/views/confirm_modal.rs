//! Centered modal dialog for all destructive/disruptive confirmation actions:
//! discarding unsaved editor changes, deleting rules/nodes/groups/profiles,
//! clearing logs, stopping the live listener, or switching elevated engines.
use crate::i18n::{
    common, engines as eng_tr, nodes as nodes_tr, profiles as prof_tr, rule_editor as re_tr,
    rules::{actions as r_act_tr, bar as bar_tr},
    settings as set_tr,
};
use crate::ui::controls::perform_delete;
use crate::ui::widgets::control::ControlExt;
use crate::ui::{palette, tokens, Confirm, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, Icon, IconName, Sizable, StyledExt,
};
use gpui_kit::*;

#[derive(Clone, Copy)]
enum Tone {
    Warning,
    Danger,
}

fn dismiss_backdrop(
    cx: &Context<ProxyFilterApp>,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    let weak = cx.weak_entity();
    move |_, _, cx| {
        let _ = weak.update(cx, |this, cx| {
            this.confirm = None;
            cx.notify();
        });
    }
}

pub(crate) fn render(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Option<Stateful<Div>> {
    match &app.confirm {
        Some(Confirm::DiscardRule) => Some(modal_frame(
            "confirm-discard-rule-modal",
            Tone::Danger,
            re_tr::discard_title(),
            re_tr::discard_warning(),
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("confirm-discard-rule-cancel")
                        .text_label(re_tr::continue_edit())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("confirm-discard-rule-yes")
                        .danger()
                        .text_label(re_tr::confirm_discard())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            this.close_rule_editor();
                            this.message(re_tr::discarded());
                            cx.notify();
                        })),
                ),
            dismiss_backdrop(cx),
            cx,
        )),
        Some(Confirm::DiscardNode) => Some(modal_frame(
            "confirm-discard-node-modal",
            Tone::Danger,
            nodes_tr::discard_node_title(),
            nodes_tr::discard_warning(),
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("confirm-discard-node-cancel")
                        .text_label(re_tr::continue_edit())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("confirm-discard-node-yes")
                        .danger()
                        .text_label(re_tr::confirm_discard())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            this.node = None;
                            this.interfaces = None;
                            cx.notify();
                        })),
                ),
            dismiss_backdrop(cx),
            cx,
        )),
        Some(Confirm::DiscardGroup) => Some(modal_frame(
            "confirm-discard-group-modal",
            Tone::Danger,
            nodes_tr::discard_group_title(),
            nodes_tr::discard_warning(),
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("confirm-discard-group-cancel")
                        .text_label(re_tr::continue_edit())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("confirm-discard-group-yes")
                        .danger()
                        .text_label(re_tr::confirm_discard())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            this.group = None;
                            this.interfaces = None;
                            cx.notify();
                        })),
                ),
            dismiss_backdrop(cx),
            cx,
        )),
        Some(Confirm::DiscardProfile) => Some(modal_frame(
            "confirm-discard-profile-modal",
            Tone::Danger,
            prof_tr::discard_title(),
            prof_tr::discard_warning(),
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("confirm-discard-profile-cancel")
                        .text_label(re_tr::continue_edit())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("confirm-discard-profile-yes")
                        .danger()
                        .text_label(re_tr::confirm_discard())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            this.profile_modal = None;
                            this.profile_form = None;
                            cx.notify();
                        })),
                ),
            dismiss_backdrop(cx),
            cx,
        )),
        Some(Confirm::DeleteRule(id)) => {
            let name = app
                .core
                .config
                .read()
                .rules
                .iter()
                .find(|r| &r.id == id)
                .map(|r| r.name.clone())
                .unwrap_or_else(|| id.clone());
            let item = Confirm::DeleteRule(id.clone());
            Some(delete_modal(
                "confirm-delete-rule-modal",
                r_act_tr::delete_title(),
                r_act_tr::confirm_delete_rule(name),
                r_act_tr::confirm_delete(),
                item,
                cx,
            ))
        }
        Some(Confirm::DeleteNode(id)) => {
            let name = app
                .core
                .config
                .read()
                .proxies
                .iter()
                .find(|n| &n.id == id)
                .map(|n| n.name.clone())
                .unwrap_or_else(|| id.clone());
            let item = Confirm::DeleteNode(id.clone());
            Some(delete_modal(
                "confirm-delete-node-modal",
                nodes_tr::delete_node_title(),
                nodes_tr::confirm_delete_named(name),
                nodes_tr::confirm_delete(),
                item,
                cx,
            ))
        }
        Some(Confirm::DeleteGroup(id)) => {
            let name = app
                .core
                .config
                .read()
                .proxy_groups
                .iter()
                .find(|g| &g.id == id)
                .map(|g| g.name.clone())
                .unwrap_or_else(|| id.clone());
            let item = Confirm::DeleteGroup(id.clone());
            Some(delete_modal(
                "confirm-delete-group-modal",
                nodes_tr::delete_group_title(),
                nodes_tr::confirm_delete_named(name),
                nodes_tr::confirm_delete(),
                item,
                cx,
            ))
        }
        Some(Confirm::DeleteProfile(id)) => {
            let name = app
                .profiles_cache
                .list()
                .and_then(|list| list.iter().find(|p| &p.id == id))
                .map(|p| p.name.clone())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| id.clone());
            let item = Confirm::DeleteProfile(id.clone());
            Some(delete_modal(
                "confirm-delete-profile-modal",
                prof_tr::delete_title(),
                prof_tr::confirm_delete_named(name),
                prof_tr::confirm_delete(),
                item,
                cx,
            ))
        }
        Some(Confirm::ClearLogs) => Some(modal_frame(
            "confirm-clear-logs-modal",
            Tone::Danger,
            set_tr::clear_logs(),
            set_tr::clear_logs_warning(),
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("confirm-clear-logs-cancel")
                        .text_label(common::cancel())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("confirm-clear-logs-yes")
                        .danger()
                        .text_label(set_tr::confirm_clear_logs())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.confirm = None;
                            this.clear_logs(window, cx);
                            cx.notify();
                        })),
                ),
            dismiss_backdrop(cx),
            cx,
        )),
        Some(Confirm::Stop) => Some(modal_frame(
            "confirm-stop-modal",
            Tone::Warning,
            bar_tr::stop_listening(),
            bar_tr::stop_warning(),
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("confirm-modal-cancel")
                        .text_label(common::cancel())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("confirm-modal-stop")
                        .danger()
                        .text_label(bar_tr::confirm_action())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            this.report(this.core.stop_engine(), bar_tr::listen_stopped());
                            cx.notify();
                        })),
                ),
            dismiss_backdrop(cx),
            cx,
        )),
        Some(Confirm::Engine(review)) => {
            let warning = super::engines::review_warning(review)?;
            let (title, danger, actions) = super::engines::confirm_modal_actions(review, cx);
            let close_on_backdrop = super::engines::cancel_listener(review, cx);
            Some(modal_frame(
                "confirm-engine-modal",
                if danger { Tone::Danger } else { Tone::Warning },
                title,
                warning,
                actions,
                close_on_backdrop,
                cx,
            ))
        }
        None => None,
    }
}

fn delete_modal(
    id: &'static str,
    title: impl Into<SharedString>,
    body: impl Into<SharedString>,
    confirm_label: &'static str,
    item: Confirm,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    modal_frame(
        id,
        Tone::Danger,
        title,
        body,
        h_flex()
            .justify_end()
            .gap_2()
            .child(
                Button::new("confirm-delete-cancel")
                    .text_label(common::cancel())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.confirm = None;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("confirm-delete-yes")
                    .danger()
                    .text_label(confirm_label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.confirm = None;
                        perform_delete(this, &item, window, cx);
                        cx.notify();
                    })),
            ),
        dismiss_backdrop(cx),
        cx,
    )
}

fn modal_frame(
    id: &'static str,
    tone: Tone,
    title: impl Into<SharedString>,
    warning: impl Into<SharedString>,
    actions: Div,
    on_close: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let theme = cx.theme().clone();
    let (icon_color, badge_icon) = match tone {
        Tone::Warning => (theme.warning, AssetIcon::ShieldAlert),
        Tone::Danger => (theme.danger, AssetIcon::ShieldAlert),
    };
    let header = h_flex()
        .items_center()
        .justify_between()
        .gap_2()
        .px_4()
        .py_3()
        .border_b_1()
        .border_color(theme.border)
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .size_7()
                        .rounded_full()
                        .bg(palette::status_tint(icon_color, theme.is_dark()))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new(badge_icon)
                                .with_size(px(15.))
                                .text_color(icon_color),
                        ),
                )
                .child(
                    div()
                        .text_size(tokens::BODY)
                        .font_semibold()
                        .text_color(theme.foreground)
                        .child(title.into()),
                ),
        )
        .child(
            Button::new("confirm-modal-close")
                .dense()
                .ghost()
                .icon(IconName::Close)
                .accessibility_label(eng_tr::cancelled())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirm = None;
                    this.gate.invalidate();
                    cx.notify();
                })),
        );

    let dialog = v_flex()
        .id(id)
        .w(px(440.))
        .max_w_full()
        .rounded(tokens::CARD_RADIUS)
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(header)
        .child(
            v_flex()
                .p_4()
                .gap_4()
                .child(
                    div()
                        .text_size(tokens::BODY)
                        .text_color(theme.muted_foreground)
                        .child(warning.into()),
                )
                .child(actions),
        );

    div()
        .id("confirm-modal-backdrop")
        .occlude()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .p_6()
        .flex()
        .items_center()
        .justify_center()
        .bg(hsla(0., 0., 0., 0.52))
        .on_mouse_down(MouseButton::Left, on_close)
        .child(dialog)
}
