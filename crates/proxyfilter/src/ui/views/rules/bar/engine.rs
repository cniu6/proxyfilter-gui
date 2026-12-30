//! Engine group of the quick bar: mode dropdown (reserved engines listed but
//! disabled), live status tag, listen address and the start/stop control.
//! Reuse the engine page’s asynchronous actions and confirmation dialog.
use crate::i18n::rules::bar as tr;
use crate::ui::mode_icons::mode_icon;
use crate::ui::shell::NavTab;
use crate::ui::tokens;
use crate::ui::widgets::control::{self, ControlExt};
use crate::ui::widgets::label;
use crate::ui::{components::engine_status_tag, views::engines, ProxyFilterApp};
use crate::ui::{mode_label, stack_label};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::Button, h_flex, menu::PopupMenuItem, theme::ActiveTheme, Disableable, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::EngineMode;
use proxyfilter_engine::{EngineDescriptor, EngineStatus};

pub(super) fn group(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    let status = app.core.display_status();
    let running = matches!(status, EngineStatus::Running | EngineStatus::Degraded);
    let stage_real = {
        let cfg = app.core.config.read();
        app.descriptors
            .iter()
            .find(|d| d.mode == cfg.active_engine)
            .is_some_and(|d| d.stage.runnable())
    };
    let submit = engines::quick_action(app, cx);
    let control = Button::new("bar-engine-control")
        .icon(if running {
            AssetIcon::Square
        } else {
            AssetIcon::Play
        })
        .text_label(if running {
            tr::stop_listening()
        } else {
            tr::start_listening()
        })
        .disabled(!stage_real)
        .tooltip(if stage_real {
            if running {
                tr::stop_warning()
            } else {
                tr::start_listening()
            }
        } else {
            tr::engine_not_implemented()
        })
        .on_click(move |_, window, cx| submit(None, window, cx));
    h_flex()
        .items_center()
        .gap_1p5()
        .child(picker(app, cx))
        .child(engine_status_tag(status, cx))
        .child(control)
}

/// Only runnable (real or experimental) engines are selectable — the same gate the engines page uses.
/// Everything else lands in the disabled 「预留（不可用）」 group.
fn mode_groups(descriptors: &[EngineDescriptor]) -> (Vec<EngineMode>, Vec<EngineMode>) {
    let mut real = Vec::new();
    let mut reserved = Vec::new();
    for desc in descriptors {
        if !engines::offered_here(desc.mode) {
            continue;
        }
        if desc.stage.runnable() {
            real.push(desc.mode);
        } else {
            reserved.push(desc.mode);
        }
    }
    (real, reserved)
}

fn picker(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> impl IntoElement {
    let (active, label, stack, address, served) = {
        let cfg = app.core.config.read();
        (
            cfg.active_engine,
            stack_label(&cfg),
            cfg.stacked_engines.clone(),
            app.core.main_address(&cfg),
            cfg.port_serves_main_listener(),
        )
    };
    let (modes, reserved) = mode_groups(&app.descriptors);
    let stackable: Vec<EngineMode> = EngineMode::STACKABLE
        .into_iter()
        // The Mixed port is not a mode of its own in the list, so it is
        // offered whatever the list holds.
        .filter(|mode| {
            active.can_stack(*mode) && (*mode == EngineMode::MixedInbound || modes.contains(mode))
        })
        .collect();
    let submit = engines::quick_action(app, cx);
    let entity = cx.entity().downgrade();
    // Readiness is looked at when the menu opens, not on every redraw.
    let env = app.host_env.clone();
    let descriptors = app.descriptors.clone();
    control::picker("quick-engine-button")
        .icon(mode_icon(active))
        .text_label(label)
        .tooltip(tr::switch_engine())
        .picker_menu(move |menu, _window, _cx| {
            let mut menu = menu;
            if !modes.contains(&active) && !reserved.contains(&active) {
                menu = menu.item(mode_item(active, None).checked(true).disabled(true));
            }
            for mode in &modes {
                let mode = *mode;
                let select = submit.clone();
                // A mode that cannot start is greyed out and says why.
                let blocked = descriptors
                    .iter()
                    .find(|d| d.mode == mode)
                    .and_then(|d| engines::availability::blocker(d, &env));
                let off = mode == active || blocked.is_some();
                menu = menu.item(
                    mode_item(mode, blocked)
                        .checked(mode == active)
                        .disabled(off)
                        .on_click(move |_, window, cx| select(Some(mode), window, cx)),
                );
            }
            if !stackable.is_empty() {
                menu = menu
                    .item(PopupMenuItem::separator())
                    .item(control::menu_item(tr::run_beside()).disabled(true));
                for mode in &stackable {
                    let mode = *mode;
                    let port = mode == EngineMode::MixedInbound;
                    let on = stack.contains(&mode) && !(port && served);
                    let name = if port {
                        tr::beside_port(address.clone())
                    } else {
                        crate::i18n::engines::firewall_name().to_owned()
                    };
                    let app = entity.clone();
                    menu = menu.item(
                        icon_item(mode, name, None)
                            .checked(on)
                            .disabled(port && served)
                            .on_click(move |_, window, cx| {
                                let _ = app.update(cx, |this, cx| {
                                    this.set_stacked(mode, !on, window, cx);
                                });
                            }),
                    );
                }
            }
            if !reserved.is_empty() {
                menu = menu
                    .item(PopupMenuItem::separator())
                    .item(control::menu_item(tr::engine_reserved()).disabled(true));
                for mode in &reserved {
                    menu = menu.item(mode_item(*mode, None).disabled(true));
                }
            }
            menu.item(PopupMenuItem::separator()).item(
                control::menu_item_icon(AssetIcon::Settings, tr::manage_engines()).on_click({
                    let app = entity.clone();
                    move |_, _, cx| {
                        let _ = app.update(cx, |this, cx| {
                            this.navigate(NavTab::Engines);
                            cx.notify();
                        });
                    }
                }),
            )
        })
}

fn mode_item(mode: EngineMode, note: Option<String>) -> PopupMenuItem {
    icon_item(mode, mode_label(mode).into(), note)
}

/// A menu row led by the mode's icon; `note` says why it cannot be picked.
/// The icon is part of the row, so the check mark keeps its own column.
fn icon_item(mode: EngineMode, name: String, note: Option<String>) -> PopupMenuItem {
    let name = SharedString::from(name);
    let note = note.map(SharedString::from);
    PopupMenuItem::element(move |_, cx| {
        let muted = cx.theme().muted_foreground;
        let blocked = note.is_some();
        h_flex()
            .h(tokens::MENU_ITEM_H)
            .min_w_0()
            .items_center()
            .gap_2()
            .when(blocked, |row| row.opacity(0.6))
            .child(mode_icon(mode).with_size(px(15.)))
            .child(label::label(name.clone()).text_size(tokens::BODY))
            .when_some(note.clone(), |row, note| {
                row.child(
                    div()
                        .pl_2()
                        .text_size(tokens::CAPTION)
                        .text_color(muted)
                        .child(note),
                )
            })
    })
}

#[cfg(test)]
mod tests {
    use super::mode_groups;
    use proxyfilter_core::{EngineMode, ImplementationStage};
    use proxyfilter_engine::{EngineCapabilities, EngineDescriptor};

    fn desc(mode: EngineMode, stage: ImplementationStage) -> EngineDescriptor {
        EngineDescriptor {
            mode,
            name: "test",
            stage,
            capabilities: EngineCapabilities {
                tcp: true,
                udp: true,
                process_attribution: false,
                requires_admin: false,
                requires_driver: false,
            },
        }
    }

    #[test]
    fn only_runnable_engines_are_selectable() {
        let list = vec![
            desc(EngineMode::MixedInbound, ImplementationStage::Real),
            desc(EngineMode::Tun, ImplementationStage::Experimental),
            desc(
                EngineMode::WinDivert,
                ImplementationStage::PreRegisteredStub,
            ),
        ];
        let (real, reserved) = mode_groups(&list);
        assert_eq!(real, [EngineMode::Tun]);
        if crate::core::os_is("windows") {
            assert_eq!(reserved, [EngineMode::WinDivert]);
        } else {
            assert!(reserved.is_empty());
        }
        let foreign = if crate::core::os_is("windows") {
            EngineMode::PfRedirect
        } else {
            EngineMode::WfpFirewall
        };
        let (real, reserved) = mode_groups(&[desc(foreign, ImplementationStage::Real)]);
        assert!(real.is_empty() && reserved.is_empty());
        let (real, reserved) = mode_groups(&[]);
        assert!(real.is_empty() && reserved.is_empty());
    }
}
