//! Centered modal dialog for destructive/disruptive confirmation actions such as
//! stopping the live proxy listener, enabling manual PAC, or rebinding ports.
use crate::i18n::{common, engines as eng_tr, rules::bar as bar_tr};
use crate::ui::{palette, tokens, Confirm, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, Icon, IconName, Sizable, StyledExt,
};
use gpui_kit::*;

pub(crate) fn render(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Option<Stateful<Div>> {
    match &app.confirm {
        Some(Confirm::Stop) => Some(modal_frame(
            "confirm-stop-modal",
            bar_tr::stop_listening(),
            bar_tr::stop_warning(),
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("confirm-modal-cancel")
                        .small()
                        .outline()
                        .label(common::cancel())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("confirm-modal-stop")
                        .small()
                        .danger()
                        .label(bar_tr::confirm_action())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            this.report(this.core.stop_engine(), bar_tr::listen_stopped());
                            cx.notify();
                        })),
                ),
            cx.listener(|this, _, _, cx| {
                this.confirm = None;
                cx.notify();
            }),
            cx,
        )),
        Some(Confirm::Engine(review)) => {
            let warning = super::engines::review_warning(review)?;
            let (title, _, actions) = super::engines::confirm_modal_actions(review, cx);
            let close_on_backdrop = super::engines::cancel_listener(review, cx);
            Some(modal_frame(
                "confirm-engine-modal",
                title,
                warning,
                actions,
                close_on_backdrop,
                cx,
            ))
        }
        _ => None,
    }
}

fn modal_frame(
    id: &'static str,
    title: impl Into<SharedString>,
    warning: impl Into<SharedString>,
    actions: Div,
    on_close: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let theme = cx.theme().clone();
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
                        .bg(palette::status_tint(theme.warning, theme.is_dark()))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new(AssetIcon::ShieldAlert)
                                .with_size(px(15.))
                                .text_color(theme.warning),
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
                .xsmall()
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
