//! The optional OS override points to one live loopback listener by stable ID.
use crate::i18n::{common, engines as tr, shell as text};
use crate::ui::widgets::prose::prose;
use crate::ui::{
    components::{card, hint},
    tokens::BODY,
    widgets::control::{self, ControlExt},
    NavTab, ProxyFilterApp,
};
use gpui_kit::{
    component::{
        button::{Button, ButtonVariants},
        h_flex, v_flex, Disableable, StyledExt, WindowExt,
    },
    prelude::FluentBuilder,
    *,
};
use proxyfilter_core::EngineMode;
use proxyfilter_engine::EngineStatus;
use std::net::SocketAddr;

pub(in crate::ui) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let page = super::ports::render(app, cx);
    if app.ports.editing() {
        return page;
    }
    let cfg = app.core.config.read();
    let active = app.core.is_os_system_proxy_applied();
    let selected = app.core.system_port_id();
    let mut options = Vec::new();
    if cfg.active_engine == EngineMode::MixedInbound
        && app.core.engine_status() == EngineStatus::Running
    {
        options.push((None, cfg.mixed_listen_addr.clone()));
    }
    for p in &cfg.proxy_ports {
        if p.listen_addr
            .parse::<SocketAddr>()
            .is_ok_and(|addr| addr.ip().is_loopback())
            && app.core.port_stats(&p.id).running
        {
            options.push((
                Some(p.id.clone()),
                format!("{} · {}", p.name, p.listen_addr),
            ));
        }
    }
    let label = options
        .iter()
        .find(|(id, _)| active && id == &selected)
        .map(|(_, name)| name.clone())
        .unwrap_or_else(|| text::os_pick().to_owned());
    let entity = cx.weak_entity();
    let revision = app.core.config_revision();
    let picker = control::picker("system-port-picker")
        .text_label(label)
        .disabled(options.is_empty() || app.system_port_pending)
        .tooltip(tr::sys_proxy_summary())
        .picker_menu(move |mut menu, _, _| {
            for (id, name) in &options {
                let entity = entity.clone();
                let id = id.clone();
                let name = name.clone();
                menu = menu.item(
                    control::menu_item(name.clone())
                        .checked(active && id == selected)
                        .on_click(move |_, window, cx| {
                            let entity = entity.clone();
                            let id = id.clone();
                            let name = name.clone();
                            window.open_dialog(cx, move |dialog, _, _| {
                                let entity = entity.clone();
                                let id = id.clone();
                                let notice = text::os_change(&name);
                                dialog
                                    .centered()
                                    .title(tr::sys_proxy_title())
                                    .child(
                                        div()
                                            .id("system-port-notice")
                                            .role(Role::Label)
                                            .aria_value(notice.clone())
                                            .child(prose(notice)),
                                    )
                                    .footer(
                                        h_flex()
                                            .justify_end()
                                            .gap_2()
                                            .child(
                                                Button::new("cancel-proxy")
                                                    .text_label(common::cancel())
                                                    .on_click(|_, window, cx| {
                                                        window.close_dialog(cx)
                                                    }),
                                            )
                                            .child(
                                                Button::new("apply-proxy")
                                                    .primary()
                                                    .text_label(tr::confirm_action())
                                                    .on_click(move |_, window, cx| {
                                                        window.close_dialog(cx);
                                                        let _ = entity.update(cx, |app, cx| {
                                                            app.update_os_proxy(
                                                                id.clone(),
                                                                true,
                                                                revision,
                                                                cx,
                                                            )
                                                        });
                                                    }),
                                            ),
                                    )
                            });
                        }),
                );
            }
            menu
        });
    let controls = h_flex()
        .gap_2()
        .items_center()
        .flex_wrap()
        .child(picker)
        .when(active, |row| {
            row.child(
                Button::new("restore-system-port")
                    .text_label(text::os_off())
                    .disabled(app.system_port_pending)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.update_os_proxy(None, false, revision, cx)
                    })),
            )
        });
    page.child(
        card(cx)
            .gap_2()
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .justify_between()
                    .child(
                        v_flex()
                            .child(
                                div()
                                    .text_size(BODY)
                                    .font_semibold()
                                    .child(prose(tr::sys_proxy_title())),
                            )
                            .when(active, |col| {
                                col.child(hint(tr::sys_proxy_applied_badge(), cx))
                            }),
                    )
                    .child(controls),
            )
            .child(hint(text::os_note(), cx)),
    )
}

impl ProxyFilterApp {
    fn update_os_proxy(
        &mut self,
        id: Option<String>,
        enable: bool,
        revision: u64,
        cx: &mut Context<Self>,
    ) {
        if self.system_port_pending || self.active_tab != NavTab::Ports || self.exiting {
            return;
        }
        self.system_port_pending = true;
        let core = self.core.clone();
        let task = cx
            .background_executor()
            .spawn(async move { core.select_system_proxy(id, enable, revision) });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |app, cx| {
                app.system_port_pending = false;
                match result {
                    Ok(()) if enable => app.success(tr::sys_proxy_enabled()),
                    Ok(()) => app.message(tr::sys_proxy_restored()),
                    Err(err) => app.problem(
                        &err.context(crate::problem::Problem::new(text::os_fail, "PF4080")),
                    ),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
