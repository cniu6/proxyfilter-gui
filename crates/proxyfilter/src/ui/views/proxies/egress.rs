//! The egress adapter of a node or a group: the system route or adapters.
use crate::i18n::{nodes as tr, ports as ports_tr, rules::editor as rules_tr};
use crate::ui::widgets::egress_picker::{egress_picker, EgressPicker};
use crate::ui::widgets::nic_picker::NicOption;
use crate::ui::{components::hint, controls::interface_toggle, ProxyFilterApp};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// `set` writes the choice into whichever draft is open; `None` is the system route.
pub(super) fn field(
    app: &ProxyFilterApp,
    key: &'static str,
    chosen: Option<&str>,
    set: fn(&mut ProxyFilterApp, Option<String>),
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let picker = egress_picker(
        EgressPicker {
            key,
            value: chosen,
            no_adapter: Some((tr::system_route(), ports_tr::nic_system_hint())),
            options: NicOption::all(app.adapters()),
            loaded: app.interfaces.is_some(),
        },
        set,
        cx,
    );
    v_flex()
        .gap_2()
        .child(hint(rules_tr::egress_nic(), cx))
        // A row of its own keeps the button from stretching across the editor.
        .child(h_flex().child(interface_toggle(app, cx)))
        .child(picker)
        .when_some(chosen, |field, id| {
            field.child(hint(app.interface_label(id, tr::system_route()), cx))
        })
}
