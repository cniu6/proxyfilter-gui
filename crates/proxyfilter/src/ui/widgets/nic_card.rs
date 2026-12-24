//! Adapter cards: fixed-width cards that wrap into as many columns as fit, with
//! the whole adapter record in a floating card on hover. The rule editor and
//! the proxy-port form share them.
use crate::i18n::rules::editor as tr;
use crate::ui::components::hint;
use crate::ui::tokens::{BODY, CAPTION};
use gpui_kit::component::{
    button::Button, h_flex, theme::ActiveTheme, tooltip::Tooltip, v_flex, Disableable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::NetworkInterfaceInfo;

/// Every card has this width; an editor narrower than one card shrinks it.
const CARD_W: Pixels = px(264.);
/// Width of the floating detail card; long IPv6 addresses wrap inside it.
const DETAIL_W: Pixels = px(340.);
const LABEL_W: Pixels = px(80.);

pub(crate) fn speed_label(mbps: u64) -> String {
    if mbps >= 1000 {
        format!("{:.0} Gbps", mbps as f64 / 1000.)
    } else {
        format!("{mbps} Mbps")
    }
}

pub(crate) fn name_of(nic: &NetworkInterfaceInfo) -> &str {
    if nic.friendly_name.is_empty() {
        &nic.name
    } else {
        &nic.friendly_name
    }
}

pub(crate) fn state_of(nic: &NetworkInterfaceInfo) -> &'static str {
    if nic.is_up {
        tr::online()
    } else {
        tr::unavailable()
    }
}

/// Label and value pairs for the floating card. A platform that does not
/// report a field gets no row for it rather than a blank or a zero.
fn detail_rows(nic: &NetworkInterfaceInfo) -> Vec<(&'static str, String)> {
    let kind = if nic.is_physical {
        tr::nic_physical()
    } else {
        tr::nic_virtual()
    };
    let system_name = if nic.name == name_of(nic) {
        String::new()
    } else {
        nic.name.clone()
    };
    let mut rows = vec![
        (tr::nic_status(), state_of(nic).to_owned()),
        (tr::nic_type(), kind.to_owned()),
        (tr::nic_system_name(), system_name),
        ("IPv4", nic.ipv4.join("\n")),
        ("IPv6", nic.ipv6.join("\n")),
        (tr::nic_gateway(), nic.gateway.clone().unwrap_or_default()),
        ("MAC", nic.mac.clone().unwrap_or_default()),
    ];
    if nic.speed_mbps > 0 {
        rows.push((tr::nic_speed(), speed_label(nic.speed_mbps)));
    }
    if nic.if_index > 0 {
        rows.push((tr::nic_if_index(), nic.if_index.to_string()));
    }
    rows.retain(|(_, value)| !value.is_empty());
    rows
}

fn detail(title: &str, rows: &[(&'static str, String)], cx: &App) -> Div {
    let muted = cx.theme().muted_foreground;
    v_flex()
        .w(DETAIL_W)
        .py_1()
        .gap_1()
        .child(
            div()
                .text_size(BODY)
                .font_semibold()
                .child(title.to_owned()),
        )
        .children(rows.iter().map(|(label, value)| {
            h_flex()
                .items_start()
                .gap_2()
                .text_size(CAPTION)
                .child(
                    div()
                        .w(LABEL_W)
                        .flex_shrink_0()
                        .text_color(muted)
                        .child(*label),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .children(value.split('\n').map(|line| div().child(line.to_owned()))),
                )
        }))
}

/// What one card shows. A choice that is not an adapter (system default,
/// loopback) leaves `nic` empty and gets no floating card.
pub(crate) struct NicCard<'a> {
    /// Element-id namespace; unique for each grid on screen.
    pub key: &'static str,
    pub index: usize,
    pub title: String,
    pub summary: String,
    pub nic: Option<&'a NetworkInterfaceInfo>,
    pub selected: bool,
    pub enabled: bool,
}

/// The row the cards wrap in.
pub(crate) fn grid() -> Div {
    h_flex().w_full().flex_wrap().gap_2()
}

pub(crate) fn card(
    spec: NicCard,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let NicCard {
        key,
        index,
        title,
        summary,
        nic,
        selected,
        enabled,
    } = spec;
    let inner = h_flex()
        .w_full()
        .items_center()
        .gap_2()
        .min_w_0()
        .child(
            div()
                .w(px(8.))
                .h(px(8.))
                .rounded_full()
                .flex_shrink_0()
                .bg(if enabled {
                    cx.theme().success
                } else {
                    cx.theme().muted_foreground
                }),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().text_size(BODY).truncate().child(title.clone()))
                .child(hint(summary.clone(), cx).truncate()),
        );
    let button = Button::new((key, index))
        .w_full()
        .h_auto()
        .min_h(crate::ui::tokens::CONTROL_H)
        .px_2()
        .py_1p5()
        .toggled(selected)
        .accessibility_label(format!("{title} · {summary}"))
        .child(inner)
        .when(selected, |button| {
            let primary = cx.theme().primary;
            button.bg(primary.opacity(0.16)).border_color(primary)
        })
        .disabled(!enabled)
        .on_click(on_click);
    let floating = nic.map(|nic| (name_of(nic).to_owned(), detail_rows(nic)));
    // The hover sits on the wrapper so offline (disabled) adapters explain
    // themselves too.
    div()
        .id(SharedString::from(format!("{key}-hover-{index}")))
        .w(CARD_W)
        .max_w_full()
        .when_some(floating, |wrapper, (name, rows)| {
            wrapper.tooltip(move |window, cx| {
                let (name, rows) = (name.clone(), rows.clone());
                Tooltip::element(move |_, cx| detail(&name, &rows, cx)).build(window, cx)
            })
        })
        .child(button)
}

#[cfg(test)]
mod tests {
    use super::detail_rows;
    use proxyfilter_core::NetworkInterfaceInfo;

    fn nic() -> NetworkInterfaceInfo {
        NetworkInterfaceInfo {
            id: "id".into(),
            luid: 0,
            if_index: 7,
            name: "eth0".into(),
            friendly_name: "eth0".into(),
            ipv4: vec!["192.0.2.5".into()],
            ipv6: vec!["2001:db8::1".into(), "2001:db8::2".into()],
            gateway: Some("192.0.2.1".into()),
            mac: None,
            speed_mbps: 0,
            is_up: true,
            is_physical: true,
        }
    }

    #[test]
    fn unknown_values_are_left_out() {
        let rows = detail_rows(&nic());
        let labels: Vec<_> = rows.iter().map(|(label, _)| *label).collect();
        assert!(!labels.contains(&"MAC"));
        assert!(rows.iter().all(|(_, value)| !value.is_empty()));
    }

    #[test]
    fn every_address_is_listed_in_the_detail() {
        let rows = detail_rows(&nic());
        assert!(rows.contains(&("IPv6", "2001:db8::1\n2001:db8::2".into())));
    }
}
