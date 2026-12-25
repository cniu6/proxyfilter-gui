//! Encryption-at-rest settings card and enable/change/disable passphrase modal.
use crate::i18n::encryption as tr;
use crate::problem::Problem;
use crate::ui::components::setting_icon_row;
use crate::ui::shell::overlay;
use crate::ui::widgets::control::{input, ControlExt};
use crate::ui::widgets::pill::semantic_badge;
use crate::ui::widgets::prose::prose;
use crate::ui::widgets::resizable::{self, Spec};
use crate::ui::{palette, tokens, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    input::{InputEvent, InputState},
    scroll::ScrollableElement,
    theme::ActiveTheme,
    v_flex, Disableable, Icon, IconName, Sizable, StyledExt,
};
use gpui_kit::*;
use proxyfilter_core::MAX_PASSPHRASE_BYTES;
use std::sync::Arc;
use zeroize::Zeroizing;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum EncryptionOp {
    Enable,
    Change,
    Disable,
}

pub(in crate::ui) struct EncryptionModal {
    op: EncryptionOp,
    current: Entity<InputState>,
    next: Entity<InputState>,
    confirm: Entity<InputState>,
    _subs: Vec<Subscription>,
    revealed: bool,
    busy: bool,
    error: Option<String>,
}

impl EncryptionModal {
    pub(in crate::ui) fn is_busy(&self) -> bool {
        self.busy
    }

    pub(in crate::ui) fn clear_error(&mut self) {
        self.error = None;
    }

    pub(in crate::ui) fn open(
        app: &mut ProxyFilterApp,
        op: EncryptionOp,
        window: &mut Window,
        cx: &mut Context<ProxyFilterApp>,
    ) {
        if app.encryption_modal.as_ref().is_some_and(|m| m.busy) {
            return;
        }
        let current = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr::current_passphrase_placeholder())
                .masked(true)
        });
        let next = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr::new_passphrase_placeholder())
                .masked(true)
        });
        let confirm = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr::confirm_passphrase_placeholder())
                .masked(true)
        });
        let on_event = |this: &mut ProxyFilterApp,
                        _: &Entity<InputState>,
                        event: &InputEvent,
                        window: &mut Window,
                        cx: &mut Context<ProxyFilterApp>| match event {
            InputEvent::PressEnter { .. } => submit(this, window, cx),
            InputEvent::Change => {
                if let Some(modal) = this.encryption_modal.as_mut() {
                    if modal.error.is_some() {
                        modal.clear_error();
                        cx.notify();
                    }
                }
            }
            _ => {}
        };
        let subs = vec![
            cx.subscribe_in(&current, window, on_event),
            cx.subscribe_in(&next, window, on_event),
            cx.subscribe_in(&confirm, window, on_event),
        ];
        let first_input = match op {
            EncryptionOp::Enable => next.clone(),
            EncryptionOp::Change | EncryptionOp::Disable => current.clone(),
        };
        let current_id = current.entity_id();
        app.confirm = None;
        app.encryption_modal = Some(Self {
            op,
            current,
            next,
            confirm,
            _subs: subs,
            revealed: false,
            busy: false,
            error: None,
        });
        first_input.update(cx, |input, cx| input.focus(window, cx));
        // `shell.rs` focuses `overlay_focus` on the first render when `overlay_open`
        // transitions to true; restore focus to the first field on the next frame.
        let weak_app = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            let same_modal = weak_app
                .read_with(cx, |app, _| {
                    app.encryption_modal
                        .as_ref()
                        .is_some_and(|m| m.current.entity_id() == current_id && !m.busy)
                })
                .unwrap_or(false);
            if same_modal {
                first_input.update(cx, |input, cx| input.focus(window, cx));
            }
        });
        cx.notify();
    }

    fn clear_inputs(&self, window: &mut Window, cx: &mut App) {
        for entity in [&self.current, &self.next, &self.confirm] {
            entity.update(cx, |state, cx| state.set_value("", window, cx));
        }
    }

    fn set_masked(&self, masked: bool, window: &mut Window, cx: &mut App) {
        for entity in [&self.current, &self.next, &self.confirm] {
            entity.update(cx, |state, cx| state.set_masked(masked, window, cx));
        }
    }
}

pub(super) fn row(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let theme = cx.theme();
    let encrypted = app.core.is_encrypted();
    let badge = if encrypted {
        semantic_badge(tr::status_encrypted(), theme.success, cx)
    } else {
        semantic_badge(tr::status_unencrypted(), theme.muted_foreground, cx)
    };
    let busy = app.encryption_modal.as_ref().is_some_and(|m| m.busy);
    let mut controls = h_flex().flex_wrap().items_center().gap_2().child(badge);
    if encrypted {
        controls = controls
            .child(
                Button::new("settings-encryption-change")
                    .text_label(tr::change_button())
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| {
                        EncryptionModal::open(this, EncryptionOp::Change, window, cx);
                    })),
            )
            .child(
                Button::new("settings-encryption-disable")
                    .danger()
                    .text_label(tr::disable_button())
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| {
                        EncryptionModal::open(this, EncryptionOp::Disable, window, cx);
                    })),
            );
    } else {
        controls = controls.child(
            Button::new("settings-encryption-enable")
                .primary()
                .text_label(tr::enable_button())
                .disabled(busy)
                .on_click(cx.listener(|this, _, window, cx| {
                    EncryptionModal::open(this, EncryptionOp::Enable, window, cx);
                })),
        );
    }
    setting_icon_row(
        if encrypted {
            AssetIcon::ShieldCheck
        } else {
            AssetIcon::Shield
        },
        tr::row_title(),
        tr::row_summary(),
        controls,
        cx,
    )
}

pub(in crate::ui) fn close_modal(
    app: &mut ProxyFilterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    if let Some(modal) = app.encryption_modal.take() {
        if modal.busy {
            app.encryption_modal = Some(modal);
            return;
        }
        modal.clear_inputs(window, cx);
        cx.notify();
    }
}

fn submit(app: &mut ProxyFilterApp, window: &mut Window, cx: &mut Context<ProxyFilterApp>) {
    let Some(modal) = app.encryption_modal.as_mut() else {
        return;
    };
    if modal.busy {
        return;
    }
    let op = modal.op;
    let cur_pw = Zeroizing::new(modal.current.read(cx).value().to_string());
    let new_pw = Zeroizing::new(modal.next.read(cx).value().to_string());
    let confirm_pw = Zeroizing::new(modal.confirm.read(cx).value().to_string());

    if matches!(op, EncryptionOp::Change | EncryptionOp::Disable) {
        if cur_pw.is_empty() {
            modal.error = Some(tr::empty_error().to_owned());
            let target = modal.current.clone();
            target.update(cx, |input, cx| input.focus(window, cx));
            cx.notify();
            return;
        }
        if cur_pw.len() > MAX_PASSPHRASE_BYTES {
            modal.error = Some(tr::too_long_error().to_owned());
            let target = modal.current.clone();
            target.update(cx, |input, cx| input.focus(window, cx));
            cx.notify();
            return;
        }
    }
    if matches!(op, EncryptionOp::Enable | EncryptionOp::Change) {
        if new_pw.is_empty() {
            modal.error = Some(tr::empty_error().to_owned());
            let target = modal.next.clone();
            target.update(cx, |input, cx| input.focus(window, cx));
            cx.notify();
            return;
        }
        if new_pw.len() > MAX_PASSPHRASE_BYTES {
            modal.error = Some(tr::too_long_error().to_owned());
            let target = modal.next.clone();
            target.update(cx, |input, cx| input.focus(window, cx));
            cx.notify();
            return;
        }
        if new_pw.as_str() != confirm_pw.as_str() {
            modal.error = Some(tr::mismatch_error().to_owned());
            let target = modal.confirm.clone();
            target.update(cx, |input, cx| input.focus(window, cx));
            cx.notify();
            return;
        }
    }
    drop(confirm_pw);

    modal.busy = true;
    modal.error = None;
    let core = Arc::clone(&app.core);
    let task = cx.background_executor().spawn(async move {
        let res = match op {
            EncryptionOp::Enable => core.enable_encryption(new_pw.as_str()),
            EncryptionOp::Change => core.change_passphrase(cur_pw.as_str(), new_pw.as_str()),
            EncryptionOp::Disable => core.disable_encryption(cur_pw.as_str()),
        };
        drop(cur_pw);
        drop(new_pw);
        res
    });
    let weak_window = window.window_handle();
    // Spawn on the app entity (not the window) so closing/hiding the window
    // mid-migration cannot wedge `modal.busy` permanently.
    cx.spawn(async move |weak, cx| {
        let outcome = task.await;
        let _ = weak.update(cx, |this, cx| match outcome {
            Ok(()) => {
                if let Some(modal) = this.encryption_modal.take() {
                    let _ = cx.update_window(weak_window, |_, window, cx| {
                        modal.clear_inputs(window, cx);
                    });
                }
                let msg = match op {
                    EncryptionOp::Enable => tr::enabled_toast(),
                    EncryptionOp::Change => tr::changed_toast(),
                    EncryptionOp::Disable => tr::disabled_toast(),
                };
                this.success(msg);
                cx.notify();
            }
            Err(err) => {
                let problem = Problem::from_error(&err);
                let focus_target = this.encryption_modal.as_mut().map(|modal| {
                    modal.busy = false;
                    modal.error = Some(format!("{problem} · {}", problem.code()));
                    match modal.op {
                        EncryptionOp::Enable => modal.next.clone(),
                        EncryptionOp::Change | EncryptionOp::Disable => modal.current.clone(),
                    }
                });
                if let Some(target) = focus_target {
                    let _ = cx.update_window(weak_window, |_, window, cx| {
                        target.update(cx, |input, cx| input.focus(window, cx));
                    });
                }
                cx.notify();
            }
        });
    })
    .detach();
    cx.notify();
}

const SPEC: Spec = Spec::small("encryption", 460.);

pub(in crate::ui) fn render_modal(
    app: &ProxyFilterApp,
    cx: &Context<ProxyFilterApp>,
) -> Option<Stateful<Div>> {
    let modal = app.encryption_modal.as_ref()?;
    let theme = cx.theme().clone();
    let dark = theme.is_dark();
    let (title, body, confirm_label, danger) = match modal.op {
        EncryptionOp::Enable => (
            tr::enable_modal_title(),
            tr::enable_modal_body(),
            tr::confirm_enable(),
            false,
        ),
        EncryptionOp::Change => (
            tr::change_modal_title(),
            tr::change_modal_body(),
            tr::confirm_change(),
            false,
        ),
        EncryptionOp::Disable => (
            tr::disable_modal_title(),
            tr::disable_modal_body(),
            tr::confirm_disable(),
            true,
        ),
    };
    let accent = if danger { theme.danger } else { theme.primary };
    let icon = if danger {
        AssetIcon::ShieldAlert
    } else {
        AssetIcon::ShieldCheck
    };

    let mut fields = v_flex().gap_3();
    if matches!(modal.op, EncryptionOp::Change | EncryptionOp::Disable) {
        fields = fields.child(
            v_flex()
                .gap_1()
                .child(
                    div()
                        .text_size(tokens::CAPTION)
                        .text_color(theme.muted_foreground)
                        .child(tr::current_passphrase_label()),
                )
                .child(input(&modal.current, tr::current_passphrase_label())),
        );
    }
    if matches!(modal.op, EncryptionOp::Enable | EncryptionOp::Change) {
        fields = fields
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_size(tokens::CAPTION)
                            .text_color(theme.muted_foreground)
                            .child(tr::new_passphrase_label()),
                    )
                    .child(input(&modal.next, tr::new_passphrase_label())),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_size(tokens::CAPTION)
                            .text_color(theme.muted_foreground)
                            .child(tr::confirm_passphrase_label()),
                    )
                    .child(input(&modal.confirm, tr::confirm_passphrase_label())),
            )
            .child(
                div()
                    .text_size(tokens::CAPTION)
                    .text_color(theme.muted_foreground)
                    .child(prose(tr::weak_hint())),
            );
    }

    let reveal_label = if modal.revealed {
        tr::unlock_hide()
    } else {
        tr::unlock_show()
    };

    let error_box = modal.error.as_ref().map(|text| {
        div()
            .w_full()
            .px_3()
            .py_2()
            .rounded(tokens::ROW_RADIUS)
            .bg(palette::status_tint(theme.danger, dark))
            .border_1()
            .border_color(theme.danger.opacity(0.32))
            .text_size(tokens::CAPTION)
            .text_color(theme.danger)
            .child(prose(text.clone()))
    });

    let confirm_btn = {
        let btn = Button::new("encryption-modal-confirm")
            .text_label(if modal.busy {
                tr::working()
            } else {
                confirm_label
            })
            .disabled(modal.busy)
            .on_click(cx.listener(|this, _, window, cx| {
                submit(this, window, cx);
            }));
        if danger {
            btn.danger()
        } else {
            btn.primary()
        }
    };

    let dialog = v_flex()
        .id("encryption-modal-card")
        .rounded(tokens::CARD_RADIUS)
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, overlay::keep_focus(cx))
        .child(
            h_flex()
                .flex_shrink_0()
                .items_center()
                .justify_between()
                .gap_2()
                .px_4()
                .py_3()
                .border_b_1()
                .border_color(theme.border)
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .size_7()
                                .flex_shrink_0()
                                .rounded_full()
                                .bg(palette::status_tint(accent, dark))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(Icon::new(icon).with_size(px(15.)).text_color(accent)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(tokens::BODY)
                                .font_semibold()
                                .text_color(theme.foreground)
                                .child(title),
                        ),
                )
                .child(
                    Button::new("encryption-modal-close")
                        .ghost()
                        .icon(IconName::Close)
                        .accessibility_label(tr::cancel())
                        .disabled(modal.busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            close_modal(this, window, cx);
                        })),
                ),
        )
        .child(
            v_flex()
                .flex_auto()
                .min_h_0()
                .p_4()
                .gap_4()
                .child(
                    v_flex()
                        .id("encryption-modal-body")
                        .flex_auto()
                        .min_h_0()
                        .overflow_y_scrollbar()
                        .gap_4()
                        .child(
                            div()
                                .text_size(tokens::BODY)
                                .text_color(theme.muted_foreground)
                                .child(body),
                        )
                        .child(fields.flex_shrink_0())
                        .children(error_box),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .flex_wrap()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            Button::new("encryption-modal-reveal")
                                .ghost()
                                .text_label(reveal_label)
                                .disabled(modal.busy)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if let Some(m) = this.encryption_modal.as_mut() {
                                        m.revealed = !m.revealed;
                                        let masked = !m.revealed;
                                        m.set_masked(masked, window, cx);
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            h_flex()
                                .flex_wrap()
                                .gap_2()
                                .child(
                                    Button::new("encryption-modal-cancel")
                                        .text_label(tr::cancel())
                                        .disabled(modal.busy)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            close_modal(this, window, cx);
                                        })),
                                )
                                .child(confirm_btn),
                        ),
                ),
        );

    let dialog = resizable::dialog(app, SPEC, dialog, cx);
    let weak = cx.weak_entity();
    Some(
        div()
            .id("encryption-modal-backdrop")
            .role(Role::Dialog)
            .aria_label(title)
            .aria_description(body)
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
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    close_modal(this, window, cx);
                });
            })
            .child(dialog),
    )
}
