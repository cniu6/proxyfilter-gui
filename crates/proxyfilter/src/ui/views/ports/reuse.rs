//! Taking over an account another port already uses.
use crate::i18n::ports as tr;
use crate::ui::widgets::control::{self, ControlExt};
use crate::ui::ProxyFilterApp;
use gpui_kit::component::h_flex;
use gpui_kit::*;
use proxyfilter_core::{AppConfig, PortAuth};
use std::rc::Rc;

/// The name a port goes by on screen.
pub(super) fn port_name(cfg: &AppConfig, id: Option<&str>) -> String {
    match id {
        None => tr::main_port_title().to_owned(),
        Some(id) => cfg
            .proxy_ports
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.name.clone())
            .unwrap_or_default(),
    }
}

/// The accounts other ports use, each labelled with the ports that have it.
fn reusable(cfg: &AppConfig, own: Option<&str>) -> Vec<(PortAuth, String)> {
    cfg.accounts()
        .into_iter()
        .filter(|(_, users)| users.iter().any(|user| user.as_deref() != own))
        .map(|(account, users)| {
            let names: Vec<String> = users.iter().map(|u| port_name(cfg, u.as_deref())).collect();
            let label = tr::account_reuse_item(&account.username, names.join(", "));
            (account, label)
        })
        .collect()
}

/// A menu of the accounts other ports use; nothing when there are none.
pub(super) fn reuse_picker(
    id: &'static str,
    cfg: &AppConfig,
    own: Option<&str>,
    cx: &Context<ProxyFilterApp>,
    choose: impl Fn(&mut ProxyFilterApp, PortAuth, &mut Window, &mut Context<ProxyFilterApp>) + 'static,
) -> Option<Div> {
    let accounts = reusable(cfg, own);
    if accounts.is_empty() {
        return None;
    }
    let entity = cx.weak_entity();
    let choose = Rc::new(choose);
    let picker = control::picker(id)
        .text_label(tr::account_reuse())
        .picker_menu(move |mut menu, _, _| {
            for (account, label) in &accounts {
                let entity = entity.clone();
                let choose = choose.clone();
                let account = account.clone();
                menu = menu.item(control::menu_item(label.clone()).on_click(
                    move |_, window, cx| {
                        let _ = entity.update(cx, |app, cx| {
                            choose(app, account.clone(), window, cx);
                            cx.notify();
                        });
                    },
                ));
            }
            menu
        });
    Some(h_flex().child(picker))
}
