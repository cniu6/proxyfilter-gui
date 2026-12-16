//! The 「用作条件」 bar shown under a picked connection row: per-term
//! checkboxes plus 【加入草稿】 or 【用它新建规则】.
use super::conn_data::CondFlags;
use crate::i18n::rules::pickers as tr;
use crate::ui::widgets::control::ControlExt;
use crate::ui::{components::hint, ProxyFilterApp};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    h_flex,
    theme::ActiveTheme,
    v_flex, Disableable,
};
use gpui_kit::*;

#[derive(Clone, Copy)]
enum CondField {
    App,
    Target,
    Port,
    Protocol,
}

fn cond_check(
    id: &'static str,
    label: String,
    checked: bool,
    field: CondField,
    cx: &Context<ProxyFilterApp>,
) -> Checkbox {
    let entity = cx.entity().downgrade();
    Checkbox::new(id)
        .label(label)
        .checked(checked)
        .on_change(move |value, _, cx| {
            let _ = entity.update(cx, |this, cx| {
                let cond = &mut this.rule_screen.connections.cond;
                match field {
                    CondField::App => cond.app = *value,
                    CondField::Target => cond.target = *value,
                    CondField::Port => cond.port = *value,
                    CondField::Protocol => cond.protocol = *value,
                }
                cx.notify();
            });
        })
}

fn any_checked(cond: &CondFlags) -> bool {
    cond.app || cond.target || cond.port || cond.protocol
}

pub(super) fn condition_bar(
    app: &ProxyFilterApp,
    has_draft: bool,
    cx: &Context<ProxyFilterApp>,
) -> Option<Div> {
    let conn = &app.rule_screen.connections;
    let picked = conn.selected.clone()?;
    let cond = conn.cond;
    let theme = cx.theme();
    let mut checks = h_flex().gap_3().items_center().flex_wrap();
    if let Some(term) = &picked.app_term {
        checks = checks.child(cond_check(
            "conn-cond-app",
            tr::app_filter(term),
            cond.app,
            CondField::App,
            cx,
        ));
    }
    if let Some(term) = &picked.host_term {
        checks = checks.child(cond_check(
            "conn-cond-target",
            tr::target_filter(term),
            cond.target,
            CondField::Target,
            cx,
        ));
    }
    if let Some(port) = picked.port_term {
        checks = checks.child(cond_check(
            "conn-cond-port",
            tr::port_filter(port),
            cond.port,
            CondField::Port,
            cx,
        ));
    }
    checks = checks.child(cond_check(
        "conn-cond-proto",
        tr::protocol_prefix(picked.protocol.label()),
        cond.protocol,
        CondField::Protocol,
        cx,
    ));
    let action = if has_draft {
        Button::new("conn-apply")
            .primary()
            .text_label(tr::add_to_draft())
            .disabled(!any_checked(&cond))
            .on_click(cx.listener(|this, _, window, cx| {
                this.apply_conn_terms(window, cx);
            }))
    } else {
        Button::new("conn-seed")
            .primary()
            .text_label(tr::create_rule())
            .disabled(!picked.has_terms())
            .on_click(cx.listener(|this, _, window, cx| {
                this.seed_rule_from_conn(window, cx);
            }))
    };
    Some(
        v_flex()
            .gap_2()
            .p_2()
            .rounded(px(6.))
            .border_1()
            .border_color(theme.border)
            .child(hint(tr::as_condition(&picked.seed_name), cx))
            .child(checks)
            .child(h_flex().child(action)),
    )
}
