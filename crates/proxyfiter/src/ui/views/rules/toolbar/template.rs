//! 「模板 ▾」 dropdown for the rules toolbar.
use super::super::templates;
use crate::i18n::rules::templates as tr;
use crate::ui::ProxyFiterApp;
use gpui_kit::component::{
    button::{Button, DropdownButton},
    menu::PopupMenuItem,
    Sizable,
};
use gpui_kit::*;

/// 「模板 ▾」: each entry only opens a pre-filled draft at the top of the
/// rule list. With an unfinished draft every entry stays disabled.
pub(super) fn menu(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> DropdownButton {
    let has_draft = app.rule.is_some();
    let items = templates::menu(app);
    let entity = cx.entity().downgrade();
    DropdownButton::new("rule-templates")
        .button(
            Button::new("rule-templates-button")
                .small()
                .outline()
                .label(tr::template())
                .tooltip(tr::template_menu_hint()),
        )
        .small()
        .dropdown_menu(move |menu, _window, _cx| {
            let mut menu = menu;
            if has_draft {
                menu = menu.item(PopupMenuItem::new(tr::need_draft()).disabled(true));
            }
            for template in &items {
                let seed = template.seed.clone();
                let app_entity = entity.clone();
                menu = menu.item(
                    PopupMenuItem::new(template.label)
                        .disabled(has_draft)
                        .on_click(move |_, window, cx| {
                            let _ = app_entity.update(cx, |this, cx| {
                                this.begin_rule_seed(seed.clone(), window, cx);
                            });
                        }),
                );
            }
            menu
        })
}
