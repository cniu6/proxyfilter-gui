//! The guide under the mode list: the same modes in the same order, shallowest
//! first, each with what it does and when to use it. Two columns in a wide
//! window, one in a narrow one. A mode that cannot be turned on is shaded.
use super::{availability, descriptor, platform, state::View};
use crate::i18n::engines as tr;
use crate::ui::components::{card, hint};
use crate::ui::tokens;
use crate::ui::widgets::prose::prose;
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{h_flex, theme::ActiveTheme, v_flex, Icon, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::ImplementationStage;
use proxyfilter_engine::EngineDescriptor;

/// Where a mode stands, as one quiet line under its name.
fn standing(desc: &EngineDescriptor) -> String {
    let mut parts = Vec::new();
    if desc.stage.runnable() {
        if platform::recommended(desc.mode) {
            parts.push(tr::recommended_badge());
        }
        parts.push(if desc.capabilities.requires_admin {
            tr::matrix_badge_admin()
        } else {
            tr::matrix_badge_no_admin()
        });
        if desc.stage == ImplementationStage::Experimental {
            parts.push(tr::matrix_badge_experimental());
        }
    } else {
        parts.push(tr::matrix_badge_reserved());
    }
    parts.join(" · ")
}

fn entry(
    app: &ProxyFilterApp,
    view: View,
    desc: &EngineDescriptor,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let theme = cx.theme();
    let on = desc.mode == view.mode;
    let blocked = availability::blocker(desc, &app.host_env);
    let fix = availability::fix(desc, &app.host_env).map(|fix| {
        let id = ("guide-fix", desc.mode as usize);
        availability::install_button(id, fix, app, cx)
    });
    let dim = blocked.is_some();
    let faded = if dim { availability::FADED } else { 1. };
    let head = h_flex()
        .items_center()
        .gap_2p5()
        .child(availability::icon_tile(desc.mode, on, dim, cx))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .opacity(faded)
                .child(
                    div()
                        .text_size(tokens::BODY)
                        .font_semibold()
                        .text_color(theme.foreground)
                        .child(prose(descriptor::title(desc.mode))),
                )
                .child(
                    div()
                        .text_size(tokens::CAPTION)
                        .text_color(theme.muted_foreground)
                        .child(standing(desc)),
                ),
        );
    v_flex()
        .flex_1()
        .min_w_0()
        .p_3()
        .gap_2()
        .rounded(tokens::ROW_RADIUS)
        .border_1()
        .border_color(if on {
            theme.primary.opacity(0.55)
        } else {
            theme.border
        })
        .when(dim, |tile| tile.bg(availability::shade(cx)))
        .child(head)
        .child(
            v_flex()
                .gap_1()
                .opacity(faded)
                .child(hint(descriptor::description(desc), cx).text_color(theme.foreground))
                .child(hint(platform::usage(desc.mode), cx)),
        )
        .when_some(blocked, |tile, reason| {
            tile.child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .text_size(tokens::CAPTION)
                    .font_medium()
                    .text_color(theme.foreground)
                    .child(
                        Icon::new(AssetIcon::Ban)
                            .with_size(px(13.))
                            .text_color(theme.warning),
                    )
                    .child(div().flex_1().min_w_0().child(prose(reason)))
                    .children(fix),
            )
        })
}

pub(super) fn render(app: &ProxyFilterApp, view: View, cx: &Context<ProxyFilterApp>) -> Div {
    let theme = cx.theme();
    let os = platform::HostOs::current();
    let columns = if app.compact { 1 } else { 2 };
    let listed = super::listed(app, view);
    let rows = listed.chunks(columns).map(|pair| {
        let mut row = h_flex().w_full().items_stretch().gap_2();
        for desc in pair {
            row = row.child(entry(app, view, desc, cx));
        }
        // Keeps the last entry of an odd list the width of the others.
        // It takes a tile's padding and border so both halves measure alike.
        for _ in pair.len()..columns {
            row = row.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .p_3()
                    .border_1()
                    .border_color(transparent_black()),
            );
        }
        row
    });
    card(cx)
        .gap_2()
        .child(
            v_flex()
                .gap_0p5()
                .child(
                    div()
                        .text_size(tokens::SECTION_TITLE)
                        .font_semibold()
                        .text_color(theme.foreground)
                        .child(tr::matrix_title(os.name())),
                )
                .child(hint(tr::matrix_subtitle(), cx)),
        )
        .children(rows)
        .child(hint(tr::matrix_tip(), cx))
}
