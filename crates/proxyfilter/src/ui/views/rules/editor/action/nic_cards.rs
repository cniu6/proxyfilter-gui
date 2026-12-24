//! Egress adapter cards of the rule editor, one grid for TCP and one for the
//! UDP split.
use super::nodes::Side;
use crate::ui::widgets::nic_card::{self, name_of, speed_label, state_of, NicCard};
use crate::ui::{
    rule_draft::{RuleDraft, UdpNic},
    ProxyFilterApp,
};
use gpui_kit::*;
use proxyfilter_core::NetworkInterfaceInfo;

/// The second line of a card. Unknown values (no address, speed 0) are left out.
fn summary(nic: &NetworkInterfaceInfo) -> String {
    let mut parts = vec![state_of(nic).to_owned()];
    parts.extend(nic.ipv4.first().filter(|ip| !ip.is_empty()).cloned());
    if nic.speed_mbps > 0 {
        parts.push(speed_label(nic.speed_mbps));
    }
    parts.join(" · ")
}

pub(super) fn grid(
    app: &ProxyFilterApp,
    draft: &RuleDraft,
    side: Side,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    // The segmented controls already own ("rule-nic", 0/1) and ("rule-udp-nic", n).
    let key = match side {
        Side::Tcp => "rule-nic-row",
        Side::Udp => "rule-udp-nic-row",
    };
    let chosen = match side {
        Side::Tcp => draft.nic_id.as_deref().filter(|_| !draft.nic_any),
        Side::Udp => match &draft.udp_nic {
            UdpNic::Adapter(id) => id.as_deref(),
            _ => None,
        },
    };
    nic_card::grid().children(
        app.adapters()
            .iter()
            .enumerate()
            .map(|(index, nic)| {
                let id = nic.id.clone();
                let name = name_of(nic);
                nic_card::card(
                    NicCard {
                        key,
                        index,
                        // The state is in the second line; the title stays short.
                        title: name.to_owned(),
                        summary: summary(nic),
                        nic: Some(nic),
                        selected: chosen == Some(nic.id.as_str()),
                        enabled: nic.is_up,
                    },
                    cx.listener(move |this, _, _, cx| {
                        if let Some(draft) = this.rule.as_mut() {
                            match side {
                                Side::Tcp => {
                                    draft.nic_any = false;
                                    draft.nic_id = Some(id.clone());
                                }
                                Side::Udp => draft.udp_nic = UdpNic::Adapter(Some(id.clone())),
                            }
                            draft.touch_action();
                        }
                        cx.notify();
                    }),
                    cx,
                )
            })
            .collect::<Vec<_>>(),
    )
}

#[cfg(test)]
mod tests {
    use super::summary;
    use proxyfilter_core::NetworkInterfaceInfo;

    #[test]
    fn a_speed_the_system_did_not_report_is_not_shown_as_zero() {
        let nic = NetworkInterfaceInfo {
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
            is_up: true,
            is_physical: true,
        };
        assert!(!summary(&nic).contains("bps"));
    }
}
