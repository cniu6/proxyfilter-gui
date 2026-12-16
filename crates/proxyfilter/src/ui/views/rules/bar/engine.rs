//! Engine group of the quick bar: mode dropdown (reserved engines listed but
//! disabled), live status tag, listen address and the start/stop control.
//! Stopping arms `Confirm::Stop`, rendered by the centered `confirm_modal`.
use crate::i18n::rules::bar as tr;
use crate::ui::mode_label;
use crate::ui::shell::NavTab;
use crate::ui::widgets::control::{self, ControlExt};
use crate::ui::{components::engine_status_tag, Confirm, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{button::Button, h_flex, menu::PopupMenuItem, Disableable, IconName};
use gpui_kit::*;
use proxyfilter_core::{EngineMode, ImplementationStage};
use proxyfilter_engine::{EngineDescriptor, EngineStatus};

pub(super) fn group(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    let status = app.core.engine_status();
    let running = status == EngineStatus::Running;
    let stage_real = {
        let cfg = app.core.config.read();
        app.descriptors
            .iter()
            .find(|d| d.mode == cfg.active_engine)
            .map(|d| d.stage)
            == Some(ImplementationStage::Real)
    };
    let control = Button::new("bar-engine-control")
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
        .on_click(cx.listener(move |this, _, _, cx| {
            if running {
                this.confirm = Some(Confirm::Stop);
            } else {
                let active = this.core.config.read().active_engine;
                let readiness = proxyfilter_engine::assess_engine(active, &this.host_env);
                if cfg!(windows)
                    && readiness.level == proxyfilter_engine::ReadinessLevel::NeedsElevation
                {
                    this.open_elevation_modal(
                        crate::elevation::ElevationTarget::StartActiveEngine,
                        cx,
                    );
                    return;
                }
                this.report(this.core.start_engine(), tr::listen_started());
            }
            cx.notify();
        }));
    h_flex()
        .items_center()
        .gap_1p5()
        .child(picker(app, cx))
        .child(engine_status_tag(status, cx))
        .child(control)
}

/// Only `Real` engines are selectable — the same gate the engines page uses.
/// Everything else lands in the disabled 「预留（不可用）」 group.
fn mode_groups(descriptors: &[EngineDescriptor]) -> (Vec<EngineMode>, Vec<EngineMode>) {
    let mut real = Vec::new();
    let mut reserved = Vec::new();
    for desc in descriptors {
        if desc.stage == ImplementationStage::Real {
            real.push(desc.mode);
        } else {
            reserved.push(desc.mode);
        }
    }
    (real, reserved)
}

fn picker(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> impl IntoElement {
    let active = app.core.config.read().active_engine;
    let (modes, reserved) = mode_groups(&app.descriptors);
    let entity = cx.entity().downgrade();
    control::picker("quick-engine-button")
        .icon(AssetIcon::Radio)
        .text_label(mode_label(active))
        .tooltip(tr::switch_engine())
        .picker_menu(move |menu, _window, _cx| {
            let mut menu = menu;
            for mode in &modes {
                let mode = *mode;
                let app = entity.clone();
                menu = menu.item(
                    control::menu_item(mode_label(mode))
                        .checked(mode == active)
                        .disabled(mode == active)
                        .on_click(move |_, _, cx| {
                            let _ = app.update(cx, |this, cx| {
                                if mode == EngineMode::SystemProxyPac {
                                    // PAC consent lives on the engines page.
                                    this.navigate(NavTab::Engines);
                                } else if cfg!(windows)
                                    && proxyfilter_engine::assess_engine(mode, &this.host_env).level
                                        == proxyfilter_engine::ReadinessLevel::NeedsElevation
                                {
                                    this.open_elevation_modal(
                                        crate::elevation::ElevationTarget::Engine(mode),
                                        cx,
                                    );
                                } else {
                                    this.report(
                                        this.core.switch_engine(mode),
                                        tr::engine_switched(),
                                    );
                                }
                                cx.notify();
                            });
                        }),
                );
            }
            if !reserved.is_empty() {
                menu = menu
                    .item(PopupMenuItem::separator())
                    .item(control::menu_item(tr::engine_reserved()).disabled(true));
                for mode in &reserved {
                    menu = menu.item(control::menu_item(mode_label(*mode)).disabled(true));
                }
            }
            menu.item(PopupMenuItem::separator()).item(
                control::menu_item(tr::manage_engines())
                    .icon(IconName::Settings)
                    .on_click({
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
                anti_cheat_safe: false,
                zero_drop_on_exit: false,
                requires_admin: false,
                requires_driver: false,
                notes: String::new(),
            },
        }
    }

    #[test]
    fn only_real_engines_are_selectable() {
        let list = vec![
            desc(EngineMode::MixedInbound, ImplementationStage::Real),
            desc(EngineMode::Tun, ImplementationStage::Experimental),
            desc(
                EngineMode::WinDivert,
                ImplementationStage::PreRegisteredStub,
            ),
        ];
        let (real, reserved) = mode_groups(&list);
        assert_eq!(real, [EngineMode::MixedInbound]);
        assert_eq!(reserved, [EngineMode::Tun, EngineMode::WinDivert]);
        let (real, reserved) = mode_groups(&[]);
        assert!(real.is_empty() && reserved.is_empty());
    }
}
