//! The current mode in one compact card: status and start/stop and the
//! auto-start switch. Only modes that open a loopback port add the address
//! with Save and Test, the exit address the test found, and the opt-in system
//! proxy. Every control is the shared 32 px family.
use super::commands::{click, Event};
use super::state::{Action, View};
use super::{descriptor, platform};
use crate::core::ExitCheck;
use crate::i18n::engines as tr;
use crate::ui::components::{card, engine_status_tag, hint};
use crate::ui::widgets::control::{self, ControlExt};
use crate::ui::widgets::pill::semantic_badge;
use crate::ui::{tokens, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    switch::Switch,
    theme::ActiveTheme,
    Disableable, Icon, IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::ImplementationStage;
use proxyfilter_engine::EngineStatus;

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
    let heading = if port {
        tr::port_title().to_owned()
    } else {
        format!("{} · {}", tr::engine_title(), descriptor::title(view.mode))
    };
    let title = h_flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap_2()
        .child(
            div()
                .flex_shrink_0()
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
        .child(
            div()
                .flex_1()
                .min_w(px(220.))
                .child(control::input(&app.listener.entity(), tr::endpoint())),
        )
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
        .items_center()
        .justify_between()
        .gap_3()
        .map(|row| {
            if port {
                row.child(exit_line(app, running, cx))
            } else {
                row.child(hint(tr::no_port_note(), cx).flex_1().min_w_0())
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
                                |_, _, _, _| {},
                            );
                            cx.notify();
                        })),
                ),
        );

    let sys_proxy_on = app.core.is_os_system_proxy_applied();
    let sys_proxy_label = tr::sys_proxy_title();
    let sys_proxy_row =
        h_flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .child(Icon::new(AssetIcon::Globe).with_size(px(14.)).text_color(
                        if sys_proxy_on {
                            theme.success
                        } else {
                            theme.muted_foreground
                        },
                    ))
                    .child(
                        div()
                            .text_size(tokens::BODY)
                            .text_color(theme.foreground)
                            .truncate()
                            .child(sys_proxy_label),
                    )
                    .when(sys_proxy_on, |row| {
                        row.child(semantic_badge(
                            tr::sys_proxy_applied_badge(),
                            theme.success,
                            cx,
                        ))
                    }),
            )
            .child(
                Switch::new("os-system-proxy-toggle")
                    .accessibility_label(sys_proxy_label)
                    .tooltip(tr::sys_proxy_summary())
                    .checked(sys_proxy_on)
                    .on_change(cx.listener(|this, next: &bool, _, cx| {
                        let enable = *next;
                        // Clash-style 1-click OS system proxy: auto-start local port if stopped.
                        if enable && this.core.engine_status() != EngineStatus::Running {
                            if let Err(err) = this.core.start_engine() {
                                this.problem(&err);
                                cx.notify();
                                return;
                            }
                        }
                        match this.core.set_os_system_proxy(enable) {
                            Ok(()) => {
                                if enable {
                                    this.success(tr::sys_proxy_enabled());
                                } else {
                                    this.message(tr::sys_proxy_restored());
                                }
                            }
                            Err(err) => this.problem(&err),
                        }
                        cx.notify();
                    })),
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
        .child(div().h(px(1.)).bg(theme.border))
        .child(footer)
        .when(port, |panel| {
            panel
                .child(div().h(px(1.)).bg(theme.border))
                .child(sys_proxy_row)
        })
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
        .any(|d| d.mode == view.mode && d.stage == ImplementationStage::Real);
    let action = view.control().filter(|_| real)?;
    let stop = action == Action::Stop;
    let button = Button::new("engine-control")
        .text_label(if stop { tr::stop() } else { tr::start() })
        .on_click(click(view, Event::Select(action), cx));
    Some(if stop {
        button.into_any_element()
    } else {
        button.primary().into_any_element()
    })
}

/// The last exit check for the saved address, in one line.
fn exit_line(app: &ProxyFilterApp, running: bool, cx: &App) -> Div {
    let theme = cx.theme();
    let row = h_flex().flex_1().min_w_0().items_center().gap_1p5();
    match app.core.exit_ip() {
        Some(ExitCheck::Found { ip, ms }) => row
            .child(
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
        Some(ExitCheck::Failed(problem)) => row
            .child(
                Icon::new(IconName::CircleX)
                    .with_size(px(14.))
                    .text_color(theme.danger),
            )
            .child(
                div()
                    .text_size(tokens::BODY)
                    .text_color(theme.danger)
                    .truncate()
                    .child(tr::exit_failed(problem.text(), problem.code())),
            ),
        Some(ExitCheck::Running) => row.child(hint(tr::exit_testing(), cx)),
        None if running => row.child(hint(tr::exit_idle(), cx)),
        None => row.child(hint(tr::exit_needs_listener(), cx)),
    }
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
