//! Shared row operations: toolbar, detail bar, cards and the pinned default
//! row all build their edit/clone/remove controls here so availability and
//! confirm semantics stay identical across list styles.
use crate::i18n::rules::{actions as tr, bar as bar_tr};
use crate::ui::{components::hint, Confirm, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, Disableable, IconName, Sizable,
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
        .small()
        .outline()
        .label(tr::edit())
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
        .small()
        .outline()
        .label(tr::clone())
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
        .xsmall()
        .ghost()
        .icon(AssetIcon::SquarePen)
        .accessibility_label(tr::edit_rule(name))
        .tooltip(tr::edit())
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
                this.edit_rule(rule, w, cx);
            }
        }))
}

/// Icon-only 「克隆」; same duplicate-into-draft behaviour as the text button.
pub(in crate::ui::views::rules) fn clone_rule_icon(
    id: &str,
    name: &str,
    prefix: &'static str,
    cx: &Context<ProxyFilterApp>,
) -> Button {
    let rid = id.to_owned();
    Button::new(format!("{prefix}-clone-{rid}"))
        .xsmall()
        .ghost()
        .icon(IconName::Copy)
        .accessibility_label(tr::clone_rule(name))
        .tooltip(tr::clone())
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

/// Icon-only 「移除」; arms the same `Confirm::DeleteRule` strip.
pub(in crate::ui::views::rules) fn remove_rule_icon(
    id: &str,
    name: &str,
    prefix: &'static str,
    cx: &Context<ProxyFilterApp>,
) -> Button {
    let rid = id.to_owned();
    Button::new(format!("{prefix}-remove-{rid}"))
        .xsmall()
        .ghost()
        .icon(AssetIcon::Trash)
        .accessibility_label(tr::remove_rule(name))
        .tooltip(tr::remove())
        .on_click(cx.listener(move |this, _, _, cx| {
            this.confirm = Some(Confirm::DeleteRule(rid.clone()));
            cx.notify();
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
        .small()
        .outline()
        .label(tr::remove())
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
        .small()
        .outline()
        .label(label)
        .disabled(true)
        .tooltip(reason)
        .on_click(|_, _, _| {})
}

/// Inline confirm strip rendered below the toolbar while a rule delete is
/// armed through `Confirm::DeleteRule`.
pub(in crate::ui::views::rules) fn delete_confirm_strip(
    app: &ProxyFilterApp,
    cx: &Context<ProxyFilterApp>,
) -> Option<Div> {
    let Confirm::DeleteRule(id) = app.confirm.as_ref()? else {
        return None;
    };
    let name = app
        .core
        .config
        .read()
        .rules
        .iter()
        .find(|r| &r.id == id)
        .map(|r| r.name.clone())
        .unwrap_or_else(|| id.clone());
    let rid = id.clone();
    Some(
        h_flex()
            .items_center()
            .gap_2()
            .px_1()
            .py_1()
            .child(hint(tr::confirm_delete_rule(name), cx))
            .child(
                Button::new("rule-delete-confirm")
                    .small()
                    .danger()
                    .label(tr::confirm_delete())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let id = rid.clone();
                        let forget_id = rid.clone();
                        this.change_config(
                            tr::deleted(),
                            window,
                            cx,
                            move |cfg| cfg.rules.retain(|r| r.id != id),
                            move |app, ok, _, _| {
                                if ok {
                                    app.rule_screen.forget(&forget_id);
                                }
                            },
                        );
                        cx.notify();
                    })),
            )
            .child(
                Button::new("rule-delete-cancel")
                    .small()
                    .outline()
                    .label(bar_tr::cancel())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.confirm = None;
                        cx.notify();
                    })),
            ),
    )
}
