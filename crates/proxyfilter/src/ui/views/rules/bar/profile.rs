//! Profile group of the quick bar: reads the shared `ProfilesCache`, routes
//! switches through `profiles::ops` and opens the shared save-as name form.
use crate::i18n::{profiles as prof_tr, rules::bar as tr};
use crate::ui::views::profiles::{ops, FormKind};
use crate::ui::widgets::control::{self, ControlExt};
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{button::Button, h_flex, menu::PopupMenuItem};
use gpui_kit::*;
use proxyfilter_core::profiles::ProfileInfo;

pub(super) fn group(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    h_flex()
        .items_center()
        .gap_1()
        .child(picker(app, cx))
        .child(
            Button::new("open-config-modal")
                .icon(AssetIcon::SlidersHorizontal)
                .label_or_icon(app.small_toolbar(), tr::config_manager())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_profile_modal(window, cx);
                    cx.notify();
                })),
        )
}

/// One menu-ready profile row; error entries stay visible but disabled.
struct ProfileEntry {
    id: String,
    label: String,
    active: bool,
    disabled_reason: Option<String>,
}

/// Menu row state for one `ProfileInfo`: corrupt files keep their id and
/// reason visible, the synthetic overflow row (empty id) is never pickable.
fn profile_entry(info: &ProfileInfo, active_id: Option<&str>) -> ProfileEntry {
    ProfileEntry {
        id: info.id.clone(),
        label: profile_label(info),
        active: !info.id.is_empty() && active_id == Some(info.id.as_str()),
        disabled_reason: info.error.clone().or_else(|| {
            info.id
                .is_empty()
                .then(|| tr::profile_list_long().to_owned())
        }),
    }
}

fn picker(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> impl IntoElement {
    let active_id = app.profiles_cache.active();
    let entries: Vec<ProfileEntry> = app
        .profiles_cache
        .list()
        .map(|list| {
            let mut items: Vec<ProfileEntry> = list
                .iter()
                .map(|info| profile_entry(info, active_id))
                .collect();
            let order = &app.profile_order;
            items.sort_by_key(|e| {
                if e.id.is_empty() {
                    (1, usize::MAX)
                } else {
                    (
                        0,
                        order
                            .iter()
                            .position(|item| item == &e.id)
                            .unwrap_or(usize::MAX),
                    )
                }
            });
            items
        })
        .unwrap_or_default();
    let button_label = entries
        .iter()
        .find(|e| e.active)
        .map(|e| e.label.clone())
        .unwrap_or_else(|| prof_tr::unsaved_config().to_owned());
    let entity = cx.entity().downgrade();
    control::picker("quick-profile-button")
        // A short name must not shrink the button to a few letters wide.
        .min_w(px(120.))
        .icon(AssetIcon::Layers)
        .text_label(button_label)
        .tooltip(tr::profile_switch_hint())
        .picker_menu(move |menu, _window, _cx| {
            let mut menu = menu;
            if entries.is_empty() {
                menu = menu
                    .item(control::menu_item(tr::no_profiles()).disabled(true))
                    .item(PopupMenuItem::separator());
            } else {
                for entry in entries.iter() {
                    menu = menu.item(match &entry.disabled_reason {
                        Some(reason) => {
                            control::menu_item(tr::profile_reason(&entry.label, reason))
                                .disabled(true)
                        }
                        None => {
                            let id = entry.id.clone();
                            let app = entity.clone();
                            control::menu_item(entry.label.clone())
                                .checked(entry.active)
                                .on_click(move |_, window, cx| {
                                    let _ = app.update(cx, |this, cx| {
                                        ops::switch_profile(this, &id, window, cx);
                                    });
                                })
                        }
                    });
                }
            }
            menu.item(
                control::menu_item_icon(AssetIcon::Plus, tr::save_as_profile()).on_click({
                    let app = entity.clone();
                    move |_, window, cx| {
                        let _ = app.update(cx, |this, cx| {
                            this.drop_untouched_editors(cx);
                            if this.rule.is_some()
                                || this.node.is_some()
                                || this.group.is_some()
                                || this.chain.is_some()
                            {
                                this.message(tr::profile_save_hint());
                            } else {
                                ops::open_form(this, FormKind::SaveCurrent, "", window, cx);
                            }
                            cx.notify();
                        });
                    }
                }),
            )
            .item(PopupMenuItem::separator())
            .item(
                control::menu_item_icon(AssetIcon::Settings, tr::manage_profiles()).on_click({
                    let app = entity.clone();
                    move |_, window, cx| {
                        let _ = app.update(cx, |this, cx| {
                            this.open_profile_modal(window, cx);
                            cx.notify();
                        });
                    }
                }),
            )
        })
}

fn profile_label(info: &ProfileInfo) -> String {
    if !info.name.is_empty() {
        info.name.clone()
    } else if !info.id.is_empty() {
        info.id.clone()
    } else {
        tr::profile_list_long_short().to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::{profile_entry, profile_label};
    use proxyfilter_core::profiles::ProfileInfo;

    fn info(id: &str, name: &str, error: Option<&str>) -> ProfileInfo {
        ProfileInfo {
            id: id.to_owned(),
            name: name.to_owned(),
            summary: None,
            error: error.map(str::to_owned),
        }
    }

    #[test]
    fn error_and_overflow_entries_stay_visible_but_disabled() {
        let corrupt = info("p1", "", Some("校验失败"));
        let entry = profile_entry(&corrupt, None);
        assert_eq!(entry.label, "p1");
        assert_eq!(entry.disabled_reason.as_deref(), Some("校验失败"));
        assert!(!entry.active);

        // The synthetic trailing row carries an empty id and no error text.
        let overflow = info("", "", None);
        let entry = profile_entry(&overflow, None);
        assert_eq!(entry.label, "（列表过长）");
        assert!(entry.disabled_reason.is_some());
        assert!(!entry.active);
    }

    #[test]
    fn active_marks_only_the_matching_nonempty_id() {
        let good = info("p2", "家宽", None);
        let entry = profile_entry(&good, Some("p2"));
        assert!(entry.active);
        assert!(entry.disabled_reason.is_none());
        assert!(!profile_entry(&good, Some("other")).active);
        // An empty id can never be the active profile.
        assert!(!profile_entry(&info("", "", None), Some("")).active);
    }

    #[test]
    fn label_prefers_name_then_id() {
        assert_eq!(profile_label(&info("p", "名字", None)), "名字");
        assert_eq!(profile_label(&info("p", "", None)), "p");
        assert_eq!(profile_label(&info("", "", None)), "（列表过长）");
    }
}
