//! The optional user name and password of a port, used by the port editor
//! and the account dialog.
use crate::i18n::ports as tr;
use crate::ui::components::hint;
use crate::ui::fields::Field;
use crate::ui::widgets::control;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use proxyfilter_core::PortAuth;

pub(in crate::ui) struct AuthDraft {
    user: Field,
    password: Field,
}

impl AuthDraft {
    pub(in crate::ui) fn new(saved: Option<&PortAuth>, window: &mut Window, cx: &mut App) -> Self {
        let saved = saved.cloned().unwrap_or_default();
        Self {
            user: Field::new(saved.username, tr::auth_user, window, cx),
            password: Field::new_secret(saved.password, tr::auth_password, window, cx),
        }
    }

    /// Take over an account another port already uses.
    pub(in crate::ui) fn fill(&self, account: &PortAuth, window: &mut Window, cx: &mut App) {
        self.user.set_text(account.username.clone(), window, cx);
        self.password.set_text(account.password.clone(), window, cx);
    }

    pub(in crate::ui) fn value(&self, cx: &App) -> PortAuth {
        PortAuth {
            username: self.user.text(cx),
            password: self.password.text(cx),
        }
    }

    pub(in crate::ui) fn refresh(&self, window: &mut Window, cx: &mut App) {
        self.user.refresh(window, cx);
        self.password.refresh(window, cx);
    }

    /// The two inputs side by side, each under its label.
    pub(in crate::ui) fn render(&self, cx: &App) -> Div {
        let column = |label: &'static str, field: &Field| {
            v_flex()
                .flex_1()
                .min_w(px(180.))
                .gap_1()
                .child(hint(label, cx))
                .child(control::input(&field.entity(), label))
        };
        h_flex()
            .flex_wrap()
            .gap_2()
            .child(column(tr::auth_user(), &self.user))
            .child(column(tr::auth_password(), &self.password))
    }
}
