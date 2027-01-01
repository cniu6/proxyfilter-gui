//! The current mode in one compact card: status and start/stop and the
//! auto-start switch. Only modes that open a loopback port add the address
//! with Save and Test, the exit address the test found, and the opt-in system
//! proxy. Every control is the shared 32 px family.
use super::commands::{click, Event};
use super::state::{Action, View};
use super::{descriptor, platform};
use crate::core::{ExitCheck, ExitRoute};
use crate::i18n::{connections as conn_tr, engines as tr};
use crate::ui::components::{card, engine_status_tag, hint, horizontal_rule};
use crate::ui::mode_icons::mode_icon;
use crate::ui::views::connections::{display, proxy_names};
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::suggest::{self, listen_suggestions};
use crate::ui::{tokens, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    switch::Switch,
    theme::ActiveTheme,
    v_flex, Disableable, Icon, IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::EngineMode;
use proxyfilter_engine::EngineStatus;
use std::rc::Rc;

pub(super) fn render(
    app: &ProxyFilterApp,
    view: View,
    address: &str,
    auto_start: bool,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let theme = cx.theme();
    let running = view.status == EngineStatus::Running;
    let dirty = app.listener.text(cx) != address.trim();
    let frame = app.frame();

    // The default modes open nothing, so the port controls only appear for
    // the opt-in modes that listen on the loopback address.
    let port = platform::opens_port(view.mode);
    // A stacked Mixed port is open even though the mode itself opens none.
    let beside = (!port)
        .then(|| {
            let cfg = app.core.config.read();
            let stacked = cfg.companions().contains(&EngineMode::MixedInbound);
            stacked.then(|| app.core.main_address(&cfg))
        })
        .flatten();
    let heading = if port {
        tr::port_title().to_owned()
    } else {
        format!("{} · {}", tr::engine_title(), descriptor::title(view.mode))
    };
    let title = h_flex()
        .flex_1()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(
            mode_icon(view.mode)
                .with_size(px(18.))
                .text_color(theme.foreground),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(tokens::SECTION_TITLE)
                .font_semibold()
                .text_color(theme.foreground)
                .child(heading),
        )
        .child(engine_status_tag(view.status, cx))
        .when(port, |row| {
            row.child(hint(tr::manual_setup(), cx).min_w_0().truncate())
        });

    let address_row = h_flex()
        .when(app.compact, |row| row.flex_wrap())
        .items_center()
        .gap_2()
        .child(div().flex_1().min_w(px(220.)).child({
            let used_addrs = Rc::new({
                let cfg = app.core.config.read();
                let mut used: Vec<String> = cfg
                    .proxy_ports
                    .iter()
                    .flat_map(|p| p.addresses().into_iter().map(|a| a.to_string()))
                    .collect();
                used.extend(cfg.port_forwards.iter().map(|f| f.listen_addr.clone()));
                used
            });
            suggest::SuggestInput::input(
                &app.listener.entity(),
                tr::endpoint(),
                move |query, typed| listen_suggestions(query, typed, false, None, &used_addrs, &[]),
            )
            .common_heading(crate::i18n::common::suggest_common_listens())
            .min_popup_width(px(260.))
        }))
        .when(dirty, |row| {
            row.child(
                Button::new("revert-listener")
                    .ghost()
                    .text_label(tr::discard())
                    .on_click(click(view, Event::Revert, cx)),
            )
        })
        .child(
            Button::new("save-listener")
                .icon(AssetIcon::Check)
                .text_label(tr::save())
                .disabled(!dirty)
                .on_click(click(view, Event::Check, cx)),
        )
        .child(
            Button::new("test-exit-ip")
                .icon(IconName::Globe)
                .text_label(tr::test())
                .tooltip(tr::test_tooltip())
                .disabled(!running || matches!(app.core.exit_ip(), Some(ExitCheck::Running)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.allows(frame) {
                        return;
                    }
                    if let Err(error) = this.core.check_exit_ip() {
                        this.problem(&error);
                    }
                    cx.notify();
                })),
        );

    let footer = h_flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .map(|row| {
            if port {
                row.child(exit_line(app, running, cx))
            } else {
                let note = match &beside {
                    Some(at) => tr::stacked_port_note(at),
                    None => tr::no_port_note().into(),
                };
                row.child(hint(note, cx).flex_1().min_w_0())
            }
        })
        .child(
            h_flex()
                .flex_shrink_0()
                .items_center()
                .gap_2()
                .child(
                    Icon::new(AssetIcon::Power)
                        .with_size(px(14.))
                        .text_color(theme.muted_foreground),
                )
                .child(
                    div()
                        .text_size(tokens::BODY)
                        .text_color(theme.foreground)
                        .child(tr::auto_start_title()),
                )
                .child(
                    Switch::new("engines-auto-start")
                        .accessibility_label(tr::auto_start_title())
                        .tooltip(tr::auto_start_summary())
                        .checked(auto_start)
                        .on_change(cx.listener(|app, next: &bool, window, cx| {
                            let enabled = *next;
                            app.change_config(
                                tr::saved(),
                                window,
                                cx,
                                move |cfg| cfg.auto_start_listener = enabled,
                                |_, _, _| {},
                            );
                            cx.notify();
                        })),
                ),
        );

    card(cx)
        .gap_2()
        .child(
            // Narrow windows cannot fit the title row and the control side by
            // side; wrapping keeps the button inside the card where its clicks
            // land instead of overflowing past the clip edge.
            h_flex()
                .items_center()
                .justify_between()
                .gap_3()
                .when(app.compact, |row| row.flex_wrap())
                .child(title)
                .children(status_button(app, view, cx)),
        )
        .when(port, |panel| panel.child(address_row))
        .when_some(app.listener_failure, |panel, reason| {
            let label = tr::previous_failure(reason.text(), reason.code());
            panel.child(hint(label, cx).text_color(cx.theme().danger))
        })
        .child(horizontal_rule(cx))
        .child(footer)
}

/// Start or stop the listener. Hidden while the saved mode cannot run.
fn status_button(
    app: &ProxyFilterApp,
    view: View,
    cx: &Context<ProxyFilterApp>,
) -> Option<AnyElement> {
    let real = app
        .descriptors
        .iter()
        .any(|d| d.mode == view.mode && d.stage.runnable());
    let action = view.control().filter(|_| real)?;
    let stop = action == Action::Stop;
    let button = Button::new("engine-control")
        .text_label(if stop { tr::stop() } else { tr::start() })
        .on_click(click(view, Event::Select(action), cx));
    Some(if stop {
        button.danger().into_any_element()
    } else {
        button.primary().into_any_element()
    })
}

/// The last exit check for the saved address, and the route it took.
fn exit_line(app: &ProxyFilterApp, running: bool, cx: &App) -> Div {
    let theme = cx.theme();
    let row = h_flex().flex_1().min_w_0().items_center().gap_1p5();
    let (row, route) = match app.core.exit_ip() {
        Some(ExitCheck::Found { ip, ms, route }) => (
            row.child(
                Icon::new(IconName::CircleCheck)
                    .with_size(px(14.))
                    .text_color(theme.success),
            )
            .child(
                div()
                    .text_size(tokens::BODY)
                    .text_color(theme.foreground)
                    .child(tr::exit_found(ip, ms)),
            ),
            route,
        ),
        Some(ExitCheck::Failed { problem, route }) => (
            row.child(
                Icon::new(IconName::CircleX)
                    .with_size(px(14.))
                    .text_color(theme.danger),
            )
            .child(
                div()
                    .min_w_0()
                    .text_size(tokens::BODY)
                    .text_color(theme.danger)
                    .truncate()
                    .child(tr::exit_failed(problem.text(), problem.code())),
            ),
            route,
        ),
        Some(ExitCheck::Running) => (row.child(hint(tr::exit_testing(), cx)), None),
        None if running => (row.child(hint(tr::exit_idle(), cx)), None),
        None => (row.child(hint(tr::exit_needs_listener(), cx)), None),
    };
    v_flex()
        .flex_1()
        .min_w_0()
        .gap_1()
        .child(row)
        .when_some(route, |lines, route| {
            lines.child(hint(route_text(app, &route), cx))
        })
}

/// "Rule → where it went", and why it failed there when the engine could tell.
fn route_text(app: &ProxyFilterApp, route: &ExitRoute) -> String {
    let action = crate::format::proxy_id(&route.action)
        .and_then(|id| proxy_names(app).get(id).map(conn_tr::via_proxy))
        .unwrap_or_else(|| crate::format::action_label(&route.action));
    let mut text = tr::exit_route(conn_tr::rule_name(route.source, &route.rule), &action);
    if route.failure.is_some() {
        text.push_str(" · ");
        text.push_str(display::failure(route.failure));
    }
    text
}

#[cfg(test)]
mod tests {
    use crate::i18n::{engines as tr, with_locale, Locale};

    #[test]
    fn exit_lines_keep_the_address_and_code_in_every_language() {
        for locale in [Locale::En, Locale::Zh] {
            let (found, failed) = with_locale(locale, || {
                (
                    tr::exit_found("203.0.113.7", 128),
                    tr::exit_failed(tr::exit_timeout(), "PF4013"),
                )
            });
            assert!(found.contains("203.0.113.7") && found.contains("128"));
            assert!(failed.contains("PF4013"));
        }
    }
}
