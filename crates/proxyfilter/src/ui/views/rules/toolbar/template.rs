//! 「模板 ▾」 dropdown for the rules toolbar.
use super::super::templates;
use crate::i18n::rules::templates as tr;
use crate::ui::widgets::picker;
use crate::ui::ProxyFilterApp;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::*;

/// 「模板 ▾」: each entry only opens a pre-filled draft at the top of the
/// rule list. With an unfinished draft every entry stays disabled.
pub(in crate::ui::views::rules) fn menu(
    app: &ProxyFilterApp,
    cx: &Context<ProxyFilterApp>,
) -> impl IntoElement {
    let has_draft = app.rule.is_some();
    let items = templates::menu(app);
    let entity = cx.entity().downgrade();
    picker::trigger("rule-templates-button", cx)
        .label(tr::template())
        .tooltip(tr::template_menu_hint())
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
