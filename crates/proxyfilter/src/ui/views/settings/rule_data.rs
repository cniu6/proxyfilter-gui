//! Settings → Rule data: the GeoSite/GeoIP files and the subscribed lists that
//! rules name. Downloads happen only from the buttons here.

use crate::core::rule_data::RuleDataFault;
use crate::i18n::{self, rule_data as tr};
use crate::ui::components::setting_icon_row;
use crate::ui::fields::Field;
use crate::ui::gate::Frame;
use crate::ui::tokens::{BODY, CAPTION};
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::prose::prose;
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, Disableable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::rulesets::{self, validate_lists, RuleList};
use std::time::SystemTime;

/// The inputs of the section; they live as long as the window.
pub(in crate::ui) struct RuleDataForm {
    name: Field,
    url: Field,
    proxy: Field,
    /// One download at a time.
    busy: bool,
}

impl RuleDataForm {
    pub(in crate::ui) fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            name: Field::new_no_space("", tr::name_placeholder, window, cx),
            url: Field::new_no_space("", tr::url_placeholder, window, cx),
            proxy: Field::new_no_space("", tr::proxy_placeholder, window, cx),
            busy: false,
        }
    }

    pub(in crate::ui) fn refresh(&mut self, window: &mut Window, cx: &mut App) {
        self.name.refresh(window, cx);
        self.url.refresh(window, cx);
        self.proxy.refresh(window, cx);
    }
}

fn fault_text(fault: RuleDataFault) -> &'static str {
    match fault {
        RuleDataFault::Proxy => tr::fault_proxy(),
        RuleDataFault::Network => tr::fault_network(),
        RuleDataFault::TooLarge => tr::fault_large(),
        RuleDataFault::Rejected => tr::fault_rejected(),
        RuleDataFault::Storage => tr::fault_storage(),
        RuleDataFault::Apply => tr::fault_apply(),
    }
}

fn updated(at: Option<SystemTime>) -> String {
    at.map_or_else(
        || tr::not_downloaded().to_owned(),
        |at| {
            let at = chrono::DateTime::<chrono::Local>::from(at);
            tr::updated(at.format("%Y-%m-%d %H:%M"))
        },
    )
}

impl ProxyFilterApp {
    fn download_geo_data(&mut self, cx: &mut Context<Self>) {
        if self.rule_data.busy {
            return;
        }
        self.rule_data.busy = true;
        let task = self.core.download_geo_data(self.rule_data.proxy.text(cx));
        cx.spawn(async move |weak, cx| {
            let result = task.await.unwrap_or(Err(RuleDataFault::Network));
            let _ = weak.update(cx, |app, cx| {
                app.rule_data.busy = false;
                match result {
                    Ok(()) => app.success(tr::done()),
                    Err(fault) => app.error(fault_text(fault)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn fetch_rule_list(&mut self, url: String, cx: &mut Context<Self>) {
        if self.rule_data.busy {
            return;
        }
        self.rule_data.busy = true;
        let task = self
            .core
            .download_rule_list(url, self.rule_data.proxy.text(cx));
        cx.spawn(async move |weak, cx| {
            let result = task.await.unwrap_or(Err(RuleDataFault::Network));
            let _ = weak.update(cx, |app, cx| {
                app.rule_data.busy = false;
                match result {
                    Ok((entries, skipped)) => app.success(tr::list_done(entries, skipped)),
                    Err(fault) => app.error(fault_text(fault)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn add_rule_list(&mut self, frame: Frame, window: &mut Window, cx: &mut Context<Self>) {
        if self.rule_data.busy {
            return;
        }
        let list = RuleList {
            name: self.rule_data.name.text(cx),
            url: self.rule_data.url.text(cx),
        };
        let mut cfg = self.core.config.read().clone();
        cfg.rule_lists.push(list.clone());
        if let Err(error) = validate_lists(&cfg.rule_lists) {
            self.problem(&error);
            cx.notify();
            return;
        }
        let url = list.url;
        let window_handle = window.window_handle();
        self.apply_async(
            frame,
            cfg,
            i18n::settings::saved(),
            window,
            cx,
            move |app, ok, cx| {
                if ok {
                    let name = app.rule_data.name.entity();
                    let url_field = app.rule_data.url.entity();
                    cx.spawn(async move |_, cx| {
                        let _ = window_handle.update(cx, |_, window, cx| {
                            name.update(cx, |state, cx| state.set_value("", window, cx));
                            url_field.update(cx, |state, cx| state.set_value("", window, cx));
                        });
                    })
                    .detach();
                    app.fetch_rule_list(url, cx);
                }
            },
        );
    }

    fn remove_rule_list(
        &mut self,
        frame: Frame,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.rule_data.busy {
            return;
        }
        let mut cfg = self.core.config.read().clone();
        let Some(at) = cfg.rule_lists.iter().position(|list| list.name == name) else {
            return;
        };
        let url = cfg.rule_lists.remove(at).url;
        let file = rulesets::list_file(&url);
        let shared = cfg
            .rule_lists
            .iter()
            .any(|list| list.url == url || rulesets::list_file(&list.url) == file);
        self.apply_async(
            frame,
            cfg,
            i18n::settings::saved(),
            window,
            cx,
            move |app, ok, _| {
                if ok && !shared {
                    app.core.forget_rule_list(&url);
                }
            },
        );
    }
}

fn button(id: impl Into<ElementId>, label: &'static str, busy: bool) -> Button {
    Button::new(id).text_label(label).disabled(busy)
}

/// The two geo files and the button that downloads them.
pub(super) fn geo_row(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let status = app.core.rule_data_status();
    let file = |name: &str, at| [name, &updated(at)].join(": ");
    let detail = [
        tr::geo_summary().to_owned(),
        file(rulesets::GEOSITE_FILE, status.geosite),
        file(rulesets::GEOIP_FILE, status.geoip),
    ]
    .join("\n");
    let busy = app.rule_data.busy;
    let label = if busy {
        tr::downloading()
    } else if status.geosite.is_some() && status.geoip.is_some() {
        tr::update()
    } else {
        tr::download()
    };
    setting_icon_row(
        AssetIcon::Globe,
        tr::geo_title(),
        detail,
        button("rule-data-geo", label, busy)
            .primary()
            .on_click(cx.listener(|this, _, _, cx| this.download_geo_data(cx))),
        cx,
    )
}

pub(super) fn proxy_row(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    v_flex()
        .w_full()
        .min_w_0()
        .gap_1()
        .py_1()
        .child(app.rule_data.proxy.render(tr::proxy_title(), cx))
        .child(
            div()
                .text_size(CAPTION)
                .text_color(cx.theme().muted_foreground)
                .child(prose(tr::proxy_hint())),
        )
}

/// The subscribed lists, and the form that adds one.
pub(super) fn lists_row(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let frame = app.gate.frame(app.core.config_revision());
    let lists = app.core.config.read().rule_lists.clone();
    let busy = app.rule_data.busy;
    let muted = cx.theme().muted_foreground;
    let rows: Vec<Div> = lists
        .into_iter()
        .enumerate()
        .map(|(index, list)| {
            let when = updated(app.core.rule_list_updated(&list.url));
            let (url, name) = (list.url.clone(), list.name.clone());
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(200.))
                        .child(div().text_size(BODY).child(format!("list:{}", list.name)))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .truncate()
                                .text_size(CAPTION)
                                .text_color(muted)
                                .child(format!("{when} · {}", list.url)),
                        ),
                )
                .child(
                    button(("rule-list-update", index), tr::update(), busy).on_click(
                        cx.listener(move |this, _, _, cx| this.fetch_rule_list(url.clone(), cx)),
                    ),
                )
                .child(
                    button(("rule-list-remove", index), tr::remove(), busy).on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.remove_rule_list(frame, name.clone(), window, cx)
                        },
                    )),
                )
        })
        .collect();
    let empty = rows.is_empty();
    v_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .py_1()
        .child(
            v_flex()
                .gap_0p5()
                .child(div().text_size(BODY).child(tr::lists_title()))
                .child(
                    div()
                        .text_size(CAPTION)
                        .text_color(muted)
                        .child(prose(tr::lists_summary())),
                ),
        )
        .when(!empty, |el| el.children(rows))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_end()
                .gap_2()
                .child(
                    div()
                        .w(px(160.))
                        .child(app.rule_data.name.render(tr::name_placeholder(), cx)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(220.))
                        .child(app.rule_data.url.render("URL", cx)),
                )
                .child(button("rule-list-add", tr::add(), busy).on_click(
                    cx.listener(move |this, _, window, cx| this.add_rule_list(frame, window, cx)),
                )),
        )
}
