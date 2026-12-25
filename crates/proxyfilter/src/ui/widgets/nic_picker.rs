//! The one adapter selector: cards that wrap into as many columns as fit, with
//! the whole adapter record on hover. Every screen that picks an adapter uses
//! it, so they look and behave alike.
use super::nic_card::{self, name_of, speed_label, state_of, NicCard};
use crate::i18n::ports as tr;
use crate::ui::ProxyFilterApp;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::NetworkInterfaceInfo;
use std::rc::Rc;

/// The first card of a picker that may also use no particular adapter
/// (system default, loopback).
pub(crate) struct NoAdapter {
    pub title: &'static str,
    pub summary: &'static str,
    pub selected: bool,
}

/// One adapter card.
pub(crate) struct NicOption<'a> {
    pub nic: &'a NetworkInterfaceInfo,
    /// The single address the card stands for; `None` shows the first IPv4.
    pub address: Option<String>,
    pub selected: bool,
    pub enabled: bool,
}

impl<'a> NicOption<'a> {
    /// Every adapter, offline ones greyed; `chosen` is the saved adapter id.
    pub(crate) fn all(nics: &'a [NetworkInterfaceInfo], chosen: Option<&str>) -> Vec<Self> {
        nics.iter()
            .map(|nic| Self {
                nic,
                address: None,
                selected: chosen == Some(nic.id.as_str()),
                enabled: nic.is_up,
            })
            .collect()
    }
}

/// What was pressed.
pub(crate) enum NicPicked {
    NoAdapter,
    Adapter { id: String, address: Option<String> },
}

pub(crate) struct NicPicker<'a> {
    /// Element-id namespace; unique for each picker on screen.
    pub key: &'static str,
    pub no_adapter: Option<NoAdapter>,
    pub options: Vec<NicOption<'a>>,
    /// The saved adapter when the list has been read. One that is no longer in
    /// it stays visible as the current choice.
    pub saved: Option<&'a str>,
}

/// State, address and speed. Unknown values (no address, speed 0) are left out.
fn summary(nic: &NetworkInterfaceInfo, address: Option<&str>) -> String {
    let mut parts = vec![state_of(nic).to_owned()];
    let address = address.or_else(|| nic.ipv4.first().map(String::as_str));
    parts.extend(address.filter(|ip| !ip.is_empty()).map(str::to_owned));
    if nic.speed_mbps > 0 {
        parts.push(speed_label(nic.speed_mbps));
    }
    parts.join(" · ")
}

type Handler =
    dyn Fn(&mut ProxyFilterApp, &NicPicked, &mut Window, &mut Context<ProxyFilterApp>) + 'static;

fn press(
    handler: &Rc<Handler>,
    picked: NicPicked,
    cx: &Context<ProxyFilterApp>,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let handler = handler.clone();
    let app = cx.entity().downgrade();
    move |_, window, cx| {
        let _ = app.update(cx, |this, cx| {
            handler(this, &picked, window, cx);
            cx.notify();
        });
    }
}

pub(crate) fn nic_picker(
    spec: NicPicker,
    on_pick: impl Fn(&mut ProxyFilterApp, &NicPicked, &mut Window, &mut Context<ProxyFilterApp>)
        + 'static,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let handler: Rc<Handler> = Rc::new(on_pick);
    let key = spec.key;
    let gone = spec
        .saved
        .is_some_and(|id| !spec.options.iter().any(|o| o.nic.id == id));
    let mut grid = h_flex().w_full().flex_wrap().gap_2();
    if let Some(first) = spec.no_adapter {
        grid = grid.child(nic_card::card(
            NicCard {
                key,
                index: 0,
                title: first.title.into(),
                summary: first.summary.into(),
                nic: None,
                selected: first.selected,
                enabled: true,
            },
            press(&handler, NicPicked::NoAdapter, cx),
            cx,
        ));
    }
    for (index, option) in spec.options.into_iter().enumerate() {
        let picked = NicPicked::Adapter {
            id: option.nic.id.clone(),
            address: option.address.clone(),
        };
        grid = grid.child(nic_card::card(
            NicCard {
                key,
                // 0 belongs to the card without an adapter.
                index: index + 1,
                title: name_of(option.nic).to_owned(),
                summary: summary(option.nic, option.address.as_deref()),
                nic: Some(option.nic),
                selected: option.selected,
                enabled: option.enabled,
            },
            press(&handler, picked, cx),
            cx,
        ));
    }
    grid.when(gone, |grid| {
        grid.child(nic_card::card(
            NicCard {
                key,
                index: usize::MAX,
                title: tr::nic_gone().into(),
                summary: tr::nic_gone_hint().into(),
                nic: None,
                selected: true,
                enabled: false,
            },
            |_, _, _| {},
            cx,
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::{summary, NicOption};
    use proxyfilter_core::NetworkInterfaceInfo;

    fn nic() -> NetworkInterfaceInfo {
        NetworkInterfaceInfo {
            id: "id".into(),
            luid: 0,
            if_index: 7,
            name: "eth0".into(),
            friendly_name: "eth0".into(),
            ipv4: vec!["192.0.2.5".into()],
            ipv6: vec![],
            gateway: None,
            mac: None,
            speed_mbps: 0,
            is_up: false,
            is_physical: true,
        }
    }

    #[test]
    fn a_speed_the_system_did_not_report_is_not_shown_as_zero() {
        assert!(!summary(&nic(), None).contains("bps"));
    }

    #[test]
    fn offline_adapters_are_listed_but_cannot_be_picked() {
        let nics = [nic()];
        let options = NicOption::all(&nics, Some("id"));
        assert!(options[0].selected && !options[0].enabled);
    }
}
