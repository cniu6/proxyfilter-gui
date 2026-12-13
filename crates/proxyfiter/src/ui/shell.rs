//! Window chrome. Each page owns its scroll position, not the draft values.
mod busy;
mod scroll;
mod sidebar;

pub(super) use scroll::PageScrolls;

use super::components::{engine_status_tag, hint};
use super::{tokens, views, ProxyFiterApp};
use crate::i18n::{common, shell as tr};
use gpui_kit::component::{
    button::Button, h_flex, scroll::ScrollableElement, theme::ActiveTheme, v_flex, IconName,
    Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::RuleAction;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum NavTab {
    Overview,
    Connections,
    Rules,
    Proxies,
    NicBinding,
    Engines,
    Protection,
    Profiles,
    Settings,
}

impl NavTab {
    fn label(self) -> (&'static str, IconName) {
        match self {
            Self::Overview => (tr::overview(), IconName::LayoutDashboard),
            Self::Connections => (tr::connections(), IconName::SquareTerminal),
            Self::Rules => (tr::rules(), IconName::Settings2),
            Self::Proxies => (tr::proxies(), IconName::Globe),
            Self::NicBinding => (tr::adapters(), IconName::Network),
            Self::Engines => (tr::engines(), IconName::Cpu),
            Self::Protection => (tr::protection(), IconName::Ban),
            Self::Profiles => (tr::profiles(), IconName::FileText),
            Self::Settings => (tr::settings(), IconName::Settings),
        }
    }

    fn page(self, app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> AnyElement {
        match self {
            Self::Overview => views::overview::render(app, cx).into_any_element(),
            Self::Connections => views::connections::render(app, cx).into_any_element(),
            Self::Rules => views::rules::render(app, cx).into_any_element(),
            Self::Proxies => views::proxies::render(app, cx).into_any_element(),
            Self::NicBinding => views::nic_binding::render(app, cx).into_any_element(),
            Self::Engines => views::engines::render(app, cx).into_any_element(),
            Self::Protection => views::protection::render(app, cx).into_any_element(),
            Self::Profiles => views::profiles::render(app, cx).into_any_element(),
            Self::Settings => views::settings::render(app, cx).into_any_element(),
        }
    }
}

// Do not reveal node or adapter identifiers in the global header.
fn action_label(action: &RuleAction) -> &'static str {
    match action {
        RuleAction::Direct => common::direct(),
        RuleAction::Block => common::block(),
        RuleAction::DirectNic(_) => common::direct_nic(),
        RuleAction::Proxy(_) => tr::via_proxy(),
        RuleAction::AdaptiveGroup {
            fallback_direct: true,
            ..
        } => tr::adaptive_direct(),
        RuleAction::AdaptiveGroup { .. } => tr::adaptive_only(),
    }
}

impl ProxyFiterApp {
    fn header(&self, inset: Pixels, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let (mode, addr, action) = {
            let cfg = self.core.config.read();
            (
                super::mode_label(cfg.active_engine),
                cfg.mixed_listen_addr.clone(),
                action_label(&cfg.default_action),
            )
        };
        let title = v_flex()
            .flex_1()
            .min_w_0()
            .gap_1()
            .child(
                div()
                    .text_size(tokens::PAGE_TITLE)
                    .font_bold()
                    .child(self.active_tab.label().0),
            )
            .child(
                h_flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .when(self.compact, |row| row.flex_col().items_start().gap_0p5())
                    .child(hint(tr::scope(), cx))
                    .when(!self.compact, |row| row.child(hint("·", cx)))
                    .child(
                        div()
                            .text_size(tokens::CAPTION)
                            .font_medium()
                            .min_w_0()
                            .child(tr::fallback(action)),
                    ),
            );
        let status = h_flex()
            .items_center()
            .flex_shrink_0()
            .gap_2()
            .child(hint(mode, cx))
            .child(engine_status_tag(self.core.engine_status(), cx))
            .child(
                Button::new("listener-page")
                    .small()
                    .outline()
                    .max_w(px(180.))
                    .accessibility_label(tr::listener_label(&addr))
                    .tooltip(tr::listener_tip(&addr))
                    .label(addr)
                    .icon(IconName::Settings2)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.navigate(NavTab::Engines);
                        cx.notify();
                    })),
            );
        let diagnostic = self.core.diagnostic();
        v_flex()
            .flex_shrink_0()
            .px(inset)
            .py_3()
            .gap_2()
            .bg(theme.secondary)
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(title)
                    .child(status),
            )
            .when(
                diagnostic.is_some() || !self.status_banner.is_empty(),
                |header| {
                    // Keep unusually long failures readable without pushing the whole page out of view.
                    header.child(
                        v_flex()
                            .max_h(tokens::NOTICE_LIMIT)
                            .overflow_y_scrollbar()
                            .id(("notices", self.active_tab as usize))
                            .gap_1()
                            .when_some(diagnostic, |row, message| {
                                row.child(notice(message.into(), true, cx))
                            })
                            .when(!self.status_banner.is_empty(), |row| {
                                row.child(notice(self.status_banner.clone(), self.failed, cx))
                            }),
                    )
                },
            )
    }
}

fn notice(message: SharedString, failed: bool, cx: &App) -> Div {
    let theme = cx.theme();
    let (icon, color) = if failed {
        (IconName::CircleAlert, theme.danger)
    } else {
        (IconName::Info, theme.link)
    };
    h_flex()
        .items_start()
        .flex_shrink_0()
        .gap_2()
        .text_size(tokens::CAPTION)
        .text_color(color)
        .child(icon)
        .child(div().flex_1().min_w_0().child(message))
}

impl Render for ProxyFiterApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.compact = window.viewport_size().width < tokens::COMPACT_BELOW;
        let inset = if self.compact {
            tokens::COMPACT_INSET
        } else {
            tokens::PAGE_INSET
        };
        let pane = v_flex().flex_1().min_w_0().h_full().overflow_hidden();
        let pane = if let Some(state) = self.busy() {
            // Do not construct a normal page or clamp its saved viewport while waiting.
            pane.child(busy::render(self.active_tab, state, inset, cx))
        } else {
            let body = self.active_tab.page(self, cx);
            let page = self.page_scrolls.wrap(self.active_tab, inset, body);
            pane.child(self.header(inset, cx)).child(page)
        };
        h_flex()
            .size_full()
            .text_size(tokens::BODY)
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.sidebar(cx))
            .child(pane)
    }
}

#[cfg(test)]
mod tests;
