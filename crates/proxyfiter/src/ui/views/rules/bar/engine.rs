//! Engine group of the quick bar: mode dropdown (reserved engines listed but
//! disabled), live status tag, listen address and the start/stop control.
//! Stopping arms `Confirm::Stop`; the inline strip lives below the bar.
use crate::i18n::rules::bar as tr;
use crate::ui::mode_label;
use crate::ui::shell::NavTab;
use crate::ui::{components::engine_status_tag, Confirm, ProxyFiterApp};
use gpui_kit::component::{
    button::{Button, DropdownButton},
    h_flex,
    menu::PopupMenuItem,
    theme::ActiveTheme,
    Disableable, IconName, Sizable,
};
use gpui_kit::*;
use proxyfiter_core::{EngineMode, ImplementationStage};
use proxyfiter_engine::{EngineDescriptor, EngineStatus};

pub(super) fn group(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Div {
    let status = app.core.engine_status();
    let running = status == EngineStatus::Running;
    let (addr, stage_real) = {
        let cfg = app.core.config.read();
        let stage = app
            .descriptors
            .iter()
            .find(|d| d.mode == cfg.active_engine)
            .map(|d| d.stage);
        (
            cfg.mixed_listen_addr.clone(),
            stage == Some(ImplementationStage::Real),
        )
    };
    let control = Button::new("bar-engine-control")
        .small()
        .outline()
        .label(if running {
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
                this.report(this.core.start_engine(), tr::listen_started());
            }
            cx.notify();
        }));
    h_flex()
        .items_center()
        .gap_2()
        .child(picker(app, cx))
        .child(engine_status_tag(status, cx))
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .max_w(px(180.))
                .truncate()
                .child(addr),
        )
        .child(control)
}

pub(super) fn stop_strip(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Option<Div> {
    if app.confirm != Some(Confirm::Stop) {
        return None;
    }
    Some(
        h_flex()
            .items_center()
            .gap_2()
            .px_1()
            .py_1()
            .child(crate::ui::components::hint(tr::stop_warning(), cx))
            .child(
                Button::new("bar-engine-cancel")
                    .small()
                    .label(tr::cancel())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.confirm = None;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("bar-engine-confirm")
                    .small()
                    .label(tr::confirm_action())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.confirm = None;
                        this.report(this.core.stop_engine(), tr::listen_stopped());
                        cx.notify();
                    })),
            ),
    )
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

fn picker(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> DropdownButton {
    let active = app.core.config.read().active_engine;
    let (modes, reserved) = mode_groups(&app.descriptors);
    let entity = cx.entity().downgrade();
    DropdownButton::new("quick-engine")
        .button(
            Button::new("quick-engine-button")
                .small()
                .outline()
                .icon(IconName::Cpu)
                .label(mode_label(active))
                .tooltip(tr::switch_engine()),
        )
        .small()
        .dropdown_menu(move |menu, _window, _cx| {
            let mut menu = menu;
            for mode in &modes {
                let mode = *mode;
                let app = entity.clone();
                menu = menu.item(
                    PopupMenuItem::new(mode_label(mode))
                        .checked(mode == active)
                        .disabled(mode == active)
                        .on_click(move |_, _, cx| {
                            let _ = app.update(cx, |this, cx| {
                                if mode == EngineMode::SystemProxyPac {
                                    // PAC consent lives on the engines page.
                                    this.navigate(NavTab::Engines);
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
                    .item(PopupMenuItem::new(tr::engine_reserved()).disabled(true));
                for mode in &reserved {
                    menu = menu.item(PopupMenuItem::new(mode_label(*mode)).disabled(true));
                }
            }
            menu.item(PopupMenuItem::separator()).item(
                PopupMenuItem::new(tr::manage_engines())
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
    use proxyfiter_core::{EngineMode, ImplementationStage};
    use proxyfiter_engine::{EngineCapabilities, EngineDescriptor};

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
