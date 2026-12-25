//! The port type as an icon button: which client protocols it accepts.
use crate::i18n::ports as tr;
use crate::ui::widgets::control::{self, ControlExt};
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::*;
use proxyfilter_core::PortProtocol;
use std::rc::Rc;

pub(super) fn icon(protocol: PortProtocol) -> AssetIcon {
    match protocol {
        PortProtocol::Mixed => AssetIcon::Blend,
        PortProtocol::Http => AssetIcon::Globe,
        PortProtocol::Socks => AssetIcon::ArrowLeftRight,
    }
}

pub(super) fn label(protocol: PortProtocol) -> &'static str {
    match protocol {
        PortProtocol::Mixed => tr::type_mixed(),
        PortProtocol::Http => tr::type_http(),
        PortProtocol::Socks => tr::type_socks(),
    }
}

/// A menu of the three types on `trigger`, calling `choose` with the pick.
pub(super) fn menu(
    trigger: Button,
    current: PortProtocol,
    cx: &Context<ProxyFilterApp>,
    choose: impl Fn(&mut ProxyFilterApp, PortProtocol, &mut Window, &mut Context<ProxyFilterApp>)
        + 'static,
) -> Div {
    let entity = cx.weak_entity();
    let choose = Rc::new(choose);
    trigger.picker_menu(move |mut menu, _, _| {
        for protocol in PortProtocol::ALL {
            let entity = entity.clone();
            let choose = choose.clone();
            menu = menu.item(
                control::menu_item(label(protocol))
                    .checked(protocol == current)
                    .on_click(move |_, window, cx| {
                        let _ = entity.update(cx, |app, cx| choose(app, protocol, window, cx));
                    }),
            );
        }
        menu
    })
}

/// The 24 px icon button of a list row; `target` is `None` for the main port.
pub(super) fn row_button(
    id: impl Into<ElementId>,
    target: Option<String>,
    current: PortProtocol,
    name: &str,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let hover = tr::type_button(label(current));
    let trigger = Button::new(id)
        .dense()
        .ghost()
        .icon(icon(current))
        .accessibility_label(format!("{hover} · {name}"))
        .tooltip(hover);
    menu(trigger, current, cx, move |app, protocol, window, cx| {
        let target = target.clone();
        app.change_config(
            tr::saved(),
            window,
            cx,
            move |cfg| cfg.set_listener_protocol(target.as_deref(), protocol),
            |_, _, _| {},
        );
    })
}
