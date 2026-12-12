//! Window chrome. Each page owns its scroll position, not the draft values.
use super::components::{engine_status_tag, hint};
use super::{tokens, views, ProxyFiterApp};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    scroll::ScrollableElement,
    theme::{ActiveTheme, Theme, ThemeMode},
    v_flex, IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NavTab {
    Overview,
    Connections,
    Rules,
    Proxies,
    NicBinding,
    Engines,
    Protection,
    Profiles,
}

impl NavTab {
    const ALL: [Self; 8] = [
        Self::Overview,
        Self::Connections,
        Self::Rules,
        Self::Proxies,
        Self::NicBinding,
        Self::Engines,
        Self::Protection,
        Self::Profiles,
    ];

    fn label(self) -> (&'static str, IconName) {
        match self {
            Self::Overview => ("流量总览", IconName::LayoutDashboard),
            Self::Connections => ("连接记录", IconName::SquareTerminal),
            Self::Rules => ("分流规则", IconName::Settings2),
            Self::Proxies => ("代理节点", IconName::Globe),
            Self::NicBinding => ("网卡出口", IconName::Network),
            Self::Engines => ("监听引擎", IconName::Cpu),
            Self::Protection => ("高级防护", IconName::Settings),
            Self::Profiles => ("配置管理", IconName::FileText),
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
        }
    }
}

impl ProxyFiterApp {
    fn sidebar(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let width = if self.compact {
            tokens::COMPACT_SIDEBAR_WIDTH
        } else {
            tokens::SIDEBAR_WIDTH
        };
        v_flex()
            .w(width)
            .h_full()
            .flex_shrink_0()
            .px_2()
            .py_3()
            .gap_3()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.sidebar_border)
            .child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .px_1()
                    .py_1()
                    .font_bold()
                    .text_color(theme.sidebar_foreground)
                    .child(IconName::Network)
                    .child("ProxyFiter"),
            )
            .child(
                v_flex()
                    .flex_1()
                    .gap_1()
                    .children(NavTab::ALL.into_iter().map(|tab| {
                        let (label, icon) = tab.label();
                        let active = self.active_tab == tab;
                        let button = Button::new(("nav", tab as usize))
                            .w_full()
                            .justify_start()
                            .icon(icon)
                            .label(label)
                            .accessibility_label(if active {
                                format!("当前页面：{label}")
                            } else {
                                label.to_owned()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.navigate(tab);
                                cx.notify();
                            }));
                        if active {
                            button.primary()
                        } else {
                            button.ghost()
                        }
                    })),
            )
            .child(
                Button::new("theme")
                    .ghost()
                    .small()
                    .w_full()
                    .icon(if theme.is_dark() {
                        IconName::Sun
                    } else {
                        IconName::Moon
                    })
                    .label(if theme.is_dark() {
                        "浅色模式"
                    } else {
                        "深色模式"
                    })
                    .on_click(|_, window, cx| {
                        let next = if cx.theme().is_dark() {
                            ThemeMode::Light
                        } else {
                            ThemeMode::Dark
                        };
                        Theme::change(next, Some(window), cx);
                    }),
            )
    }

    fn header(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let (mode, addr) = {
            let cfg = self.core.config.read();
            (
                super::mode_label(cfg.active_engine),
                cfg.mixed_listen_addr.clone(),
            )
        };
        let status = self.core.engine_status();
        v_flex()
            .flex_shrink_0()
            .gap_1()
            .px_4()
            .py_3()
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(div().font_bold().child(self.active_tab.label().0))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .when(!self.compact, |this| this.child(hint(mode, cx)))
                            .child(engine_status_tag(status, cx))
                            .child(
                                Button::new("listener-page")
                                    .small()
                                    .outline()
                                    .label(addr)
                                    .accessibility_label("查看或修改本地监听地址")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.navigate(NavTab::Engines);
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .when_some(self.core.diagnostic(), |this, warning| {
                this.child(div().text_xs().text_color(theme.danger).child(warning))
            })
            .when(!self.status_banner.is_empty(), |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(if self.failed {
                            theme.danger
                        } else {
                            theme.foreground
                        })
                        .child(self.status_banner.clone()),
                )
            })
    }
}

impl Render for ProxyFiterApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.compact = window.viewport_size().width < tokens::COMPACT_BELOW;
        let body = self.active_tab.page(self, cx);
        h_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.sidebar(cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .child(self.header(cx))
                    .child(
                        div()
                            .id(("page", self.active_tab as usize))
                            .flex_1()
                            .min_h_0()
                            .when(self.compact, |this| this.p_3())
                            .when(!self.compact, |this| this.p_4())
                            .overflow_y_scrollbar()
                            .child(body),
                    ),
            )
    }
}
