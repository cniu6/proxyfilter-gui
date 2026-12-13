//! Window chrome. Each page owns its scroll position, not the draft values.
mod sidebar;

use super::components::{engine_status_tag, hint};
use super::{tokens, views, ProxyFiterApp};
use gpui_kit::component::{
    button::Button, h_flex, scroll::ScrollableElement, theme::ActiveTheme, v_flex, IconName,
    Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::RuleAction;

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

// Do not reveal node or adapter identifiers in the global header.
fn action_label(action: &RuleAction) -> &'static str {
    match action {
        RuleAction::Direct => "直连",
        RuleAction::Block => "阻断",
        RuleAction::DirectNic(_) => "指定网卡直连",
        RuleAction::Proxy(_) => "指定代理",
        RuleAction::AdaptiveGroup {
            fallback_direct: true,
            ..
        } => "自适应代理（可回退直连）",
        RuleAction::AdaptiveGroup { .. } => "自适应代理（不回退直连）",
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
                    .child(hint("仅处理接入代理的流量", cx))
                    .child(hint("·", cx))
                    .child(
                        div()
                            .text_size(tokens::CAPTION)
                            .font_medium()
                            .child(format!("未命中 → {action}")),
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
                    .accessibility_label(format!("查看或修改本地监听地址：{addr}"))
                    .tooltip(format!("查看监听设置：{addr}"))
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
                            .id("notices")
                            .max_h(tokens::NOTICE_LIMIT)
                            .overflow_y_scrollbar()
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
        let body = self.active_tab.page(self, cx);
        h_flex()
            .size_full()
            .text_size(tokens::BODY)
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.sidebar(cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .child(self.header(inset, cx))
                    .child(
                        div()
                            .id(("page", self.active_tab as usize))
                            .flex_1()
                            .min_h_0()
                            .p(inset)
                            .overflow_y_scrollbar()
                            .child(body),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{action_label, RuleAction};

    #[test]
    fn header_action_names_preserve_fallback_semantics_without_private_identifiers() {
        assert_eq!(action_label(&RuleAction::Direct), "直连");
        assert_eq!(action_label(&RuleAction::Block), "阻断");
        assert_eq!(
            action_label(&RuleAction::DirectNic("secret".into())),
            "指定网卡直连"
        );
        assert_eq!(
            action_label(&RuleAction::Proxy("secret".into())),
            "指定代理"
        );
        for (fallback_direct, expected) in [(true, "可回退直连"), (false, "不回退直连")] {
            let action = RuleAction::AdaptiveGroup {
                candidates: vec!["private".into()],
                fallback_direct,
                max_latency_ms: 500,
            };
            let label = action_label(&action);
            assert!(label.contains(expected) && !label.contains("private"));
        }
    }
}
