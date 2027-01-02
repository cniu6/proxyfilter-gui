//! The web console card: switch, ports, addresses and network cards.

mod access;

use super::rail::Row;
use crate::i18n::{settings as settings_tr, web as tr};
use crate::ui::components::{setting_icon_row, setting_icon_switch_row};
use crate::ui::fields::{choice, Field};
use crate::ui::widgets::control::{input, ControlExt};
use crate::ui::ProxyFilterApp;
use crate::web::{settings::Invalid, settings::WebSettings, WebError, WebStatus};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, Disableable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::NetworkInterfaceInfo;
use std::net::{Ipv4Addr, SocketAddr};

const FIELD_WIDTH: Pixels = px(280.);

/// The form. What is saved lives in the core; this is what is being typed.
pub(in crate::ui) struct WebForm {
    ports: Field,
    addresses: Field,
    access: access::AccessForm,
    adapters: Vec<String>,
    cards: Option<Vec<NetworkInterfaceInfo>>,
    listing: bool,
    saving: bool,
    error: Option<String>,
}

impl WebForm {
    pub(in crate::ui) fn new(
        saved: &WebSettings,
        window: &mut Window,
        cx: &mut Context<ProxyFilterApp>,
    ) -> Self {
        read_cards(cx);
        Self {
            ports: Field::new(saved.ports.clone(), tr::ports, window, cx),
            addresses: Field::new(saved.addresses.clone(), tr::addresses, window, cx),
            access: access::AccessForm::new(saved, window, cx),
            adapters: saved.adapters.clone(),
            cards: None,
            listing: true,
            saving: false,
            error: None,
        }
    }

    pub(in crate::ui) fn refresh(&self, window: &mut Window, cx: &mut App) {
        self.ports.refresh(window, cx);
        self.addresses.refresh(window, cx);
        self.access.refresh(window, cx);
    }
}

fn list_cards(app: &mut ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) {
    if !app.web_form.listing {
        app.web_form.listing = true;
        read_cards(cx);
    }
}

/// Look up the network cards off the UI thread.
fn read_cards(cx: &mut Context<ProxyFilterApp>) {
    // The browser has no background threads; its lookup is a call to the server.
    #[cfg(target_arch = "wasm32")]
    let task = proxyfilter_engine::try_list_system_interfaces_async();
    #[cfg(not(target_arch = "wasm32"))]
    let task = cx
        .background_executor()
        .spawn(async { proxyfilter_engine::try_list_system_interfaces() });
    cx.spawn(async move |weak, cx| {
        let result = task.await;
        let _ = weak.update(cx, |app, cx| {
            app.web_form.listing = false;
            match result {
                Ok(cards) => app.web_form.cards = Some(cards),
                Err(error) => app.problem(&error),
            }
            cx.notify();
        });
    })
    .detach();
}

/// What [`apply`] replaces with a new random value.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Renew {
    Nothing,
    Token,
    Entry,
}

/// Save the form with the switch set to `enabled`, off the UI thread.
fn apply(
    app: &mut ProxyFilterApp,
    enabled: bool,
    renew: Renew,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    if app.web_form.saving {
        return;
    }
    let mut wanted = app.core.web_settings();
    wanted.enabled = enabled;
    wanted.ports = app.web_form.ports.text(cx);
    wanted.addresses = app.web_form.addresses.text(cx);
    wanted.adapters = app.web_form.adapters.clone();
    // An untouched or emptied field keeps the saved path, so that flipping the
    // switch never moves the address.
    let typed = app.web_form.access.entry(cx);
    if !typed.is_empty() {
        wanted.entry = typed;
    }
    match renew {
        Renew::Nothing => {}
        Renew::Token => wanted.token.clear(),
        Renew::Entry => wanted.entry.clear(),
    }
    #[cfg(target_arch = "wasm32")]
    let entry_before = app.core.web_settings().entry;
    app.web_form.saving = true;
    app.web_form.error = None;
    let core = app.core.clone();
    let task = cx
        .background_executor()
        .spawn(async move { core.save_web_settings(wanted) });
    cx.spawn_in(window, async move |weak, cx| {
        let result = task.await;
        let _ = weak.update_in(cx, |app, window, cx| {
            app.web_form.saving = false;
            match result {
                Ok(status) => {
                    // An empty port field is saved as the default, and a
                    // console without an entry path gets a random one.
                    let saved = app.core.web_settings();
                    app.web_form.ports.set_text(saved.ports, window, cx);
                    let entry = if status.entry.is_empty() {
                        saved.entry
                    } else {
                        status.entry
                    };
                    // This page lives under the entry path: follow it.
                    #[cfg(target_arch = "wasm32")]
                    if !entry.is_empty() && entry != entry_before {
                        crate::system::go_to_entry(&entry);
                    }
                    app.web_form.access.set_entry(entry, window, cx);
                    app.message(settings_tr::saved());
                }
                Err(error) => app.web_form.error = Some(explain(&error)),
            }
            cx.notify();
        });
    })
    .detach();
    cx.notify();
}

fn explain(error: &WebError) -> String {
    match error {
        WebError::Invalid(Invalid::Port(text)) => tr::invalid_port(text),
        WebError::Invalid(Invalid::Address(text)) => tr::invalid_address(text),
        WebError::Invalid(Invalid::TooMany) => tr::too_many().to_owned(),
        WebError::Invalid(Invalid::Entry(_)) => tr::invalid_entry().to_owned(),
        WebError::Invalid(Invalid::Password) => tr::password_short().to_owned(),
        WebError::Invalid(Invalid::CurrentPassword) => tr::current_password_wrong().to_owned(),
        WebError::Save(error) | WebError::Start(error) => {
            format!("{} ({error})", tr::save_failed())
        }
    }
}

fn joined(list: impl Iterator<Item = String>) -> String {
    list.collect::<Vec<_>>().join(", ")
}

/// What the console is doing now, one sentence per line.
fn state_lines(enabled: bool, password_set: bool, status: &WebStatus) -> Vec<String> {
    let mut lines = vec![tr::summary().to_owned()];
    if !enabled {
        lines.push(tr::off().to_owned());
        return lines;
    }
    if !status.listening.is_empty() {
        lines.push(tr::listening(joined(
            status.listening.iter().map(ToString::to_string),
        )));
    }
    if !status.failed.is_empty() {
        lines.push(tr::failed(joined(
            status
                .failed
                .iter()
                .map(|(addr, reason)| format!("{addr} ({reason})")),
        )));
    }
    if !status.missing_adapters.is_empty() {
        lines.push(tr::missing(status.missing_adapters.len()));
    }
    if status.exposed {
        lines.push(tr::exposed().to_owned());
        if !password_set {
            lines.push(tr::no_password().to_owned());
        }
    }
    lines
}

pub(super) fn rows(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Vec<Row> {
    use crate::i18n::web as web_tr;
    vec![
        Row::new(web_tr::title(), web_tr::summary(), switch_row(app, cx)),
        Row::new(web_tr::ports(), web_tr::ports_summary(), ports_row(app, cx)),
        Row::new(
            web_tr::addresses(),
            web_tr::addresses_summary(),
            addresses_row(app, cx),
        ),
        Row::new(
            web_tr::adapters(),
            web_tr::adapters_summary(),
            adapters_row(app, cx),
        ),
        Row::new(web_tr::entry(), web_tr::entry_summary(), entry_row(app, cx)),
        Row::new(
            web_tr::password(),
            web_tr::password_summary(),
            password_row(app, cx),
        ),
        Row::new(
            web_tr::token(),
            web_tr::token_summary(),
            actions_row(app, cx),
        ),
    ]
}

fn switch_row(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let saved = app.core.web_settings();
    let password_set = !saved.password.is_empty();
    let mut lines = state_lines(saved.enabled, password_set, &app.core.web_status());
    lines.extend(app.web_form.error.clone());
    setting_icon_switch_row(
        "settings-web",
        AssetIcon::Globe,
        tr::title(),
        lines.join("\n"),
        saved.enabled,
        cx.listener(|app, next: &bool, window, cx| apply(app, *next, Renew::Nothing, window, cx)),
        cx,
    )
}

fn ports_row(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    setting_icon_row(
        AssetIcon::EthernetPort,
        tr::ports(),
        tr::ports_summary(),
        div()
            .w(FIELD_WIDTH)
            .child(input(&app.web_form.ports.entity(), tr::ports())),
        cx,
    )
}

fn addresses_row(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    setting_icon_row(
        AssetIcon::Network,
        tr::addresses(),
        tr::addresses_summary(),
        div()
            .w(FIELD_WIDTH)
            .child(input(&app.web_form.addresses.entity(), tr::addresses())),
        cx,
    )
}

fn loopback_only(card: &NetworkInterfaceInfo) -> bool {
    !card.ipv4.is_empty() && card.ipv4.iter().all(|ip| ip.starts_with("127."))
}

fn adapters_row(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let chosen = &app.web_form.adapters;
    let cards = app.web_form.cards.as_deref().unwrap_or_default();
    // A chosen card that is gone stays in sight so it can be removed.
    let gone = chosen
        .iter()
        .filter(|id| !cards.iter().any(|card| &card.id == *id))
        .map(|id| (id.clone(), id.clone()));
    let shown = cards
        .iter()
        // This computer is always listened on, so its loopback is no choice.
        .filter(|card| (card.is_up && !loopback_only(card)) || chosen.contains(&card.id))
        .map(|card| {
            let name = if card.friendly_name.is_empty() {
                &card.name
            } else {
                &card.friendly_name
            };
            let label = match card.ipv4.first() {
                Some(ip) => format!("{name} · {ip}"),
                None => name.clone(),
            };
            (card.id.clone(), label)
        });
    let mut chips = h_flex().flex_wrap().justify_end().gap_2();
    for (index, (id, label)) in shown.chain(gone).enumerate() {
        let active = chosen.contains(&id);
        chips = chips.child(
            choice(("settings-web-card", index), label, active, cx).on_click(cx.listener(
                move |app, _, _, cx| {
                    let adapters = &mut app.web_form.adapters;
                    match adapters.iter().position(|chosen| chosen == &id) {
                        Some(at) => {
                            adapters.remove(at);
                        }
                        None => adapters.push(id.clone()),
                    }
                    cx.notify();
                },
            )),
        );
    }
    let chips = chips.child(
        Button::new("settings-web-cards-refresh")
            .icon(AssetIcon::RefreshCw)
            .accessibility_label(tr::adapters())
            .disabled(app.web_form.listing)
            .on_click(cx.listener(|app, _, _, cx| list_cards(app, cx))),
    );
    setting_icon_row(
        AssetIcon::Wifi,
        tr::adapters(),
        tr::adapters_summary(),
        chips,
        cx,
    )
}

/// The address to type on another device when there is one to reach, else the
/// one for this computer. It carries no secret beyond the entry path.
fn shareable(status: &WebStatus, cards: &[NetworkInterfaceInfo]) -> Option<String> {
    let local = status.local_url()?;
    let open = status
        .listening
        .iter()
        .find(|addr| !addr.ip().is_loopback());
    let reachable = open.and_then(|addr| {
        if !addr.ip().is_unspecified() {
            return Some(*addr);
        }
        cards
            .iter()
            .filter(|card| card.is_up)
            .flat_map(|card| &card.ipv4)
            .filter_map(|text| text.split('/').next()?.parse::<Ipv4Addr>().ok())
            .find(|ip| !ip.is_loopback() && !ip.is_link_local())
            .map(|ip| SocketAddr::new(ip.into(), addr.port()))
    });
    Some(reachable.map_or(local, |addr| format!("http://{addr}/{}/", status.entry)))
}

/// Open the console in a browser of this computer, signed in. The link holds a
/// ticket that works once.
#[cfg(not(target_arch = "wasm32"))]
fn open_console(app: &mut ProxyFilterApp) {
    let Some(url) = app.core.web_status().local_url() else {
        return;
    };
    let opened = crate::web::local_link(&url, &app.core.web_settings().token)
        .and_then(|link| crate::system::open_local_url(&link));
    if let Err(error) = opened {
        app.problem(&error.into());
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn open_button(cx: &mut Context<ProxyFilterApp>) -> Option<Button> {
    let button = Button::new("settings-web-open")
        .icon(AssetIcon::Globe)
        .text_label(tr::open())
        .on_click(cx.listener(|app, _, _, cx| {
            open_console(app);
            cx.notify();
        }));
    Some(button)
}

/// A browser showing this page is already there.
#[cfg(target_arch = "wasm32")]
fn open_button(_: &mut Context<ProxyFilterApp>) -> Option<Button> {
    None
}

fn actions_row(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let saved = app.core.web_settings();
    let status = app.core.web_status();
    let cards = app.web_form.cards.as_deref().unwrap_or_default();
    let address = shareable(&status, cards);
    let busy = app.web_form.saving;
    let buttons = h_flex()
        .flex_wrap()
        .justify_end()
        .gap_2()
        .child(
            Button::new("settings-web-apply")
                .primary()
                .text_label(tr::apply())
                .disabled(busy)
                .on_click(cx.listener(|app, _, window, cx| {
                    let enabled = app.core.web_settings().enabled;
                    apply(app, enabled, Renew::Nothing, window, cx);
                })),
        )
        .when_some(status.local_url().zip(address), |row, (url, address)| {
            // The token travels after '#', which a browser never sends.
            let link = format!("{url}#token={}", saved.token);
            let token = saved.token.clone();
            row.children(open_button(cx))
                .child(
                    Button::new("settings-web-copy-address")
                        .icon(AssetIcon::Link)
                        .text_label(tr::copy_address())
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(address.clone()));
                        }),
                )
                // A browser on another device is not told the token.
                .when(saved.token_known(), |row| {
                    row.child(
                        Button::new("settings-web-copy-link")
                            .icon(AssetIcon::Link)
                            .text_label(tr::copy_link())
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
                            }),
                    )
                    .child(
                        Button::new("settings-web-copy-token")
                            .icon(AssetIcon::Copy)
                            .text_label(tr::token())
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(token.clone()));
                            }),
                    )
                })
                .child(
                    Button::new("settings-web-new-token")
                        .icon(AssetIcon::RefreshCcw)
                        .text_label(tr::new_token())
                        .disabled(busy)
                        .on_click(cx.listener(|app, _, window, cx| {
                            apply(app, true, Renew::Token, window, cx);
                        })),
                )
        });
    setting_icon_row(
        AssetIcon::KeyRound,
        tr::token(),
        tr::token_summary(),
        buttons,
        cx,
    )
}

use access::{entry_row, password_row};
