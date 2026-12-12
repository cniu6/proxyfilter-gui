use crate::ui::ProxyFiterApp;
use crate::ui::components::{card, section_header, stage_tag};
use gpui_kit::component::{
    Sizable, StyledExt,
    button::{Button, ButtonVariants},
    h_flex,
    tag::Tag,
    theme::ActiveTheme,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

pub fn render(app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> impl IntoElement {
    let theme = cx.theme();
    let active_engine = app.core.config.read().active_engine;

    let intro = card(cx).child(section_header(
        "八大流量拦截与路由方案注册表（EngineRegistry）",
        "统一挂载于同一 RuleEngine + LoopGuard + TelemetryStore 核心；诚实标注当前实装阶段",
        None,
        cx,
    ));

    let list = app.descriptors.iter().enumerate().map(|(idx, desc)| {
        let mode = desc.mode;
        let is_active = active_engine == mode;
        let cap = &desc.capabilities;

        h_flex()
            .p_4()
            .rounded(crate::ui::tokens::CARD_RADIUS)
            .bg(theme.secondary)
            .border_1()
            .border_color(if is_active { theme.primary } else { theme.border })
            .items_center()
            .justify_between()
            .gap_4()
            .child(
                v_flex()
                    .flex_1()
                    .gap_1p5()
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_sm()
                                    .font_bold()
                                    .text_color(theme.foreground)
                                    .child(desc.name),
                            )
                            .child(stage_tag(desc.stage))
                            .when(cap.udp, |t| {
                                t.child(Tag::info().small().outline().child("UDP/QUIC"))
                            })
                            .child(if cap.anti_cheat_safe {
                                Tag::success().small().outline().child("反作弊安全")
                            } else {
                                Tag::warning().small().outline().child("注意反作弊/CIG")
                            })
                            .when(cap.zero_drop_on_exit, |t| {
                                t.child(Tag::primary().small().outline().child("关软件不断链"))
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(cap.notes.clone()),
                    ),
            )
            .child({
                let btn = Button::new(("eng-switch", idx))
                    .small()
                    .label(if is_active { "当前启用" } else { "切换为此引擎" })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.switch_engine(mode);
                        cx.notify();
                    }));
                if is_active { btn.primary() } else { btn.outline() }
            })
    });

    v_flex().gap_3().child(intro).children(list)
}
