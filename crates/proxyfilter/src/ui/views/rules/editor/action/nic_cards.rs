//! Egress adapter cards of the rule editor, one grid for TCP and one for the
//! UDP split.
use super::nodes::Side;
use crate::ui::widgets::egress_picker::{egress_picker, EgressPicker};
use crate::ui::widgets::nic_picker::NicOption;
use crate::ui::{
    rule_draft::{RuleDraft, UdpNic},
    ProxyFilterApp,
};
use gpui_kit::*;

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
    egress_picker(
        EgressPicker {
            key,
            value: chosen,
            no_adapter: None,
            options: NicOption::all(app.adapters()),
            loaded: app.interfaces.is_some(),
        },
        move |this, value| {
            let Some(draft) = this.rule.as_mut() else {
                return;
            };
            match side {
                Side::Tcp => {
                    draft.nic_any = false;
                    draft.nic_id = value;
                }
                Side::Udp => draft.udp_nic = UdpNic::Adapter(value),
            }
            draft.touch_action();
        },
        cx,
    )
}
