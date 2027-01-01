//! What stands above the rules while an edited draft holds them: it says why
//! another rule does not open, and its arrow points back to the draft each
//! time one is tried, so the list never just looks stuck.
use crate::i18n::rule_editor as re_tr;
use crate::i18n::rules as tr;
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::motion;
use crate::ui::{tokens, ProxyFilterApp};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    Icon, IconName, Sizable,
};
use gpui_kit::*;

/// How long one reminder moves.
const MOVE_MS: u64 = 900;
/// How far the arrow reaches towards the buttons.
const REACH: f32 = 14.;

#[derive(IntoElement)]
pub(super) struct DraftBar {
    /// Counts the reminders; each new count plays the movement again.
    turn: u32,
    message: SharedString,
    actions: Div,
}

/// The arrow's swing: three reaches that die down, and at rest once arrived.
fn swing(progress: f32) -> f32 {
    (progress * 3. * std::f32::consts::PI).sin().abs() * (1. - progress)
}

/// The bar over the list: go back to the draft, or drop it.
pub(super) fn over_list(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> DraftBar {
    bar(app, cx).actions(
        h_flex()
            .gap_2()
            .child(
                Button::new("draft-bar-resume")
                    .primary()
                    .text_label(tr::resume())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.resume_rule_editor(cx);
                    })),
            )
            .child(discard_button(cx)),
    )
}

/// The bar inside the editor, shown once another rule was tried from there.
pub(super) fn in_editor(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> DraftBar {
    bar(app, cx).actions(
        h_flex()
            .gap_2()
            .child(
                Button::new("draft-bar-save")
                    .primary()
                    .text_label(re_tr::save_apply())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.save_rule(window, cx);
                        cx.notify();
                    })),
            )
            .child(discard_button(cx)),
    )
}

fn discard_button(cx: &Context<ProxyFilterApp>) -> Button {
    Button::new("draft-bar-discard")
        .text_label(tr::discard_changes())
        .on_click(cx.listener(|this, _, _, cx| {
            this.request_close_rule_editor(cx);
        }))
}

fn bar(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> DraftBar {
    let name = app
        .rule
        .as_ref()
        .map(|draft| draft.name.text(cx).trim().to_owned())
        .filter(|name| !name.is_empty());
    DraftBar {
        turn: app.rule_screen.reminders,
        message: match name {
            Some(name) => tr::unsaved(&name),
            None => tr::unsaved_new().to_owned(),
        }
        .into(),
        actions: h_flex(),
    }
}

impl DraftBar {
    fn actions(mut self, actions: Div) -> Self {
        self.actions = actions;
        self
    }
}

impl RenderOnce for DraftBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let progress = motion::shown(format!("rule-draft-bar-{}", self.turn), MOVE_MS, window, cx);
        let theme = cx.theme();
        let strong = 1. - progress;
        let fade = (progress * 3.).min(1.);
        h_flex()
            .w_full()
            .flex_shrink_0()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .rounded(tokens::ROW_RADIUS)
            .border_1()
            .border_color(theme.warning.opacity(0.45 + 0.55 * strong))
            .bg(theme.warning.opacity(0.08 + 0.24 * strong))
            .relative()
            .top(px((1. - fade) * 8.))
            .opacity(fade)
            .child(
                Icon::new(IconName::TriangleAlert)
                    .with_size(px(15.))
                    .text_color(theme.warning),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(180.))
                    .text_size(tokens::BODY)
                    .child(self.message),
            )
            .child(
                div().relative().left(px(REACH * swing(progress))).child(
                    Icon::new(IconName::ArrowRight)
                        .with_size(px(20.))
                        .text_color(theme.warning),
                ),
            )
            // Room for the arrow to reach into.
            .child(div().pl(px(REACH)).child(self.actions))
    }
}

#[cfg(test)]
mod tests {
    use super::swing;

    #[test]
    fn the_arrow_starts_and_ends_at_rest() {
        assert!(swing(0.).abs() < 1e-6);
        assert!(swing(1.).abs() < 1e-6);
        assert!(swing(0.17) > 0.5);
    }
}
