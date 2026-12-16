//! Shared row operations: toolbar, detail bar, cards and the pinned default
//! row all build their edit/clone/remove controls here so availability and
//! confirm semantics stay identical across list styles.
use crate::i18n::rules::actions as tr;
use crate::ui::widgets::control::ControlExt;
use crate::ui::{Confirm, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    Disableable,
};
use gpui_kit::*;

/// 「编辑」 for a saved rule id; the rule is resolved again at click time.
pub(in crate::ui::views::rules) fn edit_rule_button(
    id: &str,
    prefix: &'static str,
    cx: &Context<ProxyFilterApp>,
) -> Button {
    let rid = id.to_owned();
    Button::new(format!("{prefix}-edit-{rid}"))
        .text_label(tr::edit())
        .on_click(cx.listener(move |this, _, w, cx| {
            if rid == proxyfilter_core::DEFAULT_RULE_ID {
                super::open_default_editor(this, w, cx);
                return;
            }
            let rule = this
                .core
                .config
                .read()
                .rules
                .iter()
                .find(|r| r.id == rid)
                .cloned();
            if let Some(rule) = rule {
                this.edit_rule(rule, w, cx);
            }
        }))
}

/// 「克隆」 duplicates the rule into a fresh draft placed after the original.
pub(in crate::ui::views::rules) fn clone_rule_button(
    id: &str,
    prefix: &'static str,
    cx: &Context<ProxyFilterApp>,
) -> Button {
    let rid = id.to_owned();
    Button::new(format!("{prefix}-clone-{rid}"))
        .text_label(tr::clone())
        .on_click(cx.listener(move |this, _, w, cx| {
            let rule = this
                .core
                .config
                .read()
                .rules
                .iter()
                .find(|r| r.id == rid)
                .cloned();
            if let Some(rule) = rule {
                this.clone_rule(&rule, w, cx);
            }
        }))
}

/// Icon-only 「编辑」 for dense layouts; resolves and opens the same draft
/// as `edit_rule_button`.
pub(in crate::ui::views::rules) fn edit_rule_icon(
    id: &str,
    name: &str,
    prefix: &'static str,
    cx: &Context<ProxyFilterApp>,
) -> Button {
    let rid = id.to_owned();
    Button::new(format!("{prefix}-edit-{rid}"))
        .dense()
        .ghost()
        .icon(AssetIcon::SquarePen)
        .accessibility_label(tr::edit_rule(name))
        .tooltip(tr::edit())
        .on_click(cx.listener(move |this, _, w, cx| {
            if rid == proxyfilter_core::DEFAULT_RULE_ID {
                super::open_default_editor(this, w, cx);
                return;
            }
            let rule = this
                .core
                .config
                .read()
                .rules
                .iter()
                .find(|r| r.id == rid)
                .cloned();
            if let Some(rule) = rule {
                this.edit_rule(rule, w, cx);
            }
        }))
}

/// 「移除」 only arms the two-step confirm; the strip lives in the toolbar.
pub(in crate::ui::views::rules) fn remove_rule_button(
    id: &str,
    prefix: &'static str,
    cx: &Context<ProxyFilterApp>,
) -> Button {
    let rid = id.to_owned();
    Button::new(format!("{prefix}-remove-{rid}"))
        .text_label(tr::remove())
        .on_click(cx.listener(move |this, _, _, cx| {
            this.confirm = Some(Confirm::DeleteRule(rid.clone()));
            cx.notify();
        }))
}

/// Placeholder shown while an action cannot run; same label, always disabled
/// with the shared `nav_state` reason as its tooltip.
pub(in crate::ui::views::rules) fn disabled_rule_button(
    label: &'static str,
    prefix: &'static str,
    reason: &'static str,
) -> Button {
    Button::new(format!("{prefix}-none-{label}"))
        .text_label(label)
        .disabled(true)
        .tooltip(reason)
        .on_click(|_, _, _| {})
}
