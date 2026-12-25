//! Egress adapter cards of the rule editor, one grid for TCP and one for the
//! UDP split.
use super::nodes::Side;
use crate::ui::widgets::nic_picker::{nic_picker, NicOption, NicPicked, NicPicker};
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
    nic_picker(
        NicPicker {
            key,
            no_adapter: None,
            options: NicOption::all(app.adapters(), chosen),
            saved: chosen.filter(|_| app.interfaces.is_some()),
        },
        move |this, picked, _, _| {
            let (Some(draft), NicPicked::Adapter { id, .. }) = (this.rule.as_mut(), picked) else {
                return;
            };
            match side {
                Side::Tcp => {
                    draft.nic_any = false;
                    draft.nic_id = Some(id.clone());
                }
                Side::Udp => draft.udp_nic = UdpNic::Adapter(Some(id.clone())),
            }
            draft.touch_action();
        },
        cx,
    )
}
