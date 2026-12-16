//! The engine page: one compact listening-port card, then the layers. Layers
//! that stack (Mixed and the manual PAC on top of it) each have a switch;
//! reserved layers show a switch that cannot be turned on.
//! Stop, PAC consent and rebind still take a second step.
mod commands;
mod descriptor;
mod listener;
#[cfg(test)]
mod localization;
mod matrix;
mod state;

use self::{
    commands::{click, toggle, Event},
    state::{Action, View},
};
use crate::i18n::{common, engines as tr};
use crate::ui::widgets::control::ControlExt;
use crate::ui::{
    components::{hint, stage_tag},
    tokens,
    widgets::{data_table, pill::semantic_badge},
    ProxyFilterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    switch::Switch,
    theme::ActiveTheme,
    v_flex, Disableable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{EngineMode, ImplementationStage};
pub(in crate::ui) use state::Review;

/// Application layer (top) -> system hook / virtual NIC -> lowest kernel driver (bottom).
fn layer_rank(mode: EngineMode) -> u8 {
    match mode {
        EngineMode::MixedInbound => 1,
        EngineMode::SystemProxyPac => 2,
        EngineMode::WinsockHook => 3,
        EngineMode::DirectNic => 4,
        EngineMode::Tun => 5,
        EngineMode::WfpCalloutRedirect => 6,
        EngineMode::WfpFirewall => 7,
        EngineMode::WinDivert => 8,
    }
}

fn layer_label(mode: EngineMode) -> &'static str {
    match mode {
        EngineMode::MixedInbound => tr::layer_l7(),
        EngineMode::SystemProxyPac => tr::layer_pac(),
        EngineMode::WinsockHook => tr::layer_hook(),
        EngineMode::DirectNic => tr::layer_nic(),
        EngineMode::Tun => tr::layer_tun(),
        EngineMode::WfpCalloutRedirect => tr::layer_wfp_redirect(),
        EngineMode::WfpFirewall => tr::layer_wfp_fw(),
        EngineMode::WinDivert => tr::layer_kernel(),
    }
}

/// Every control observes one committed selection and the current live status.
pub(crate) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let (frame, mode, granted, address, auto_start) = {
        let cfg = app.core.config.read();
        (
            app.frame(),
            cfg.active_engine,
            cfg.manual_pac_enabled,
            cfg.mixed_listen_addr.clone(),
            cfg.auto_start_listener,
        )
    };
    let view = View {
        frame,
        mode,
        granted,
        status: app.core.engine_status(),
    };
    v_flex()
        .gap_2p5()
        .child(listener::render(app, view, &address, auto_start, cx))
        .child(layers(app, view, cx))
        .child(matrix::render(cx))
}

/// Whether a layer's switch is on, and whether the user can flip it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LayerSwitch {
    /// Mixed: the base every stacking layer runs on. Always on; the listener
    /// card starts and stops it.
    Base,
    /// Manual PAC: an opt-in layer on top of the running Mixed port.
    Optional { on: bool },
    /// Not implemented yet: off, and cannot be turned on.
    Reserved,
}

fn layer_switch(mode: EngineMode, stage: ImplementationStage, view: View) -> LayerSwitch {
    match (mode, stage) {
        (EngineMode::MixedInbound, ImplementationStage::Real) => LayerSwitch::Base,
        (EngineMode::SystemProxyPac, ImplementationStage::Real) => LayerSwitch::Optional {
            on: view.mode == EngineMode::SystemProxyPac && view.granted,
        },
        _ => LayerSwitch::Reserved,
    }
}

fn layers(app: &ProxyFilterApp, view: View, cx: &mut Context<ProxyFilterApp>) -> Div {
    let mut ordered: Vec<_> = app.descriptors.iter().collect();
    ordered.sort_by_key(|desc| layer_rank(desc.mode));
    let theme = cx.theme().clone();
    let rows = ordered.into_iter().enumerate().map(|(i, desc)| {
        let switch = layer_switch(desc.mode, desc.stage, view);
        let on = matches!(
            switch,
            LayerSwitch::Base | LayerSwitch::Optional { on: true }
        );
        let stackable = !matches!(switch, LayerSwitch::Reserved);
        let (url, copy) = if desc.mode == EngineMode::SystemProxyPac {
            super::pac::layer_extras(app, cx)
        } else {
            (None, None)
        };
        let title = descriptor::title(desc.mode);
        let control = Switch::new(("layer", i))
            .accessibility_label(title)
            .checked(on)
            .map(|s| match switch {
                LayerSwitch::Base => s.disabled(true).tooltip(tr::base_layer()),
                LayerSwitch::Optional { .. } => {
                    s.on_change(toggle(view, Action::Pac, Action::Mixed, cx))
                }
                LayerSwitch::Reserved => s.disabled(true).tooltip(tr::reserved_layer()),
            });
        h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap_2p5()
            .px_3()
            .py_2()
            .when(i > 0, |r| r.border_t_1().border_color(theme.border))
            .when(i % 2 == 1, |r| r.bg(data_table::zebra_bg(cx)))
            .child(data_table::row_rail(on, theme.primary))
            .child(
                v_flex()
                    .gap_0p5()
                    .min_w_0()
                    .flex_1()
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .flex_wrap()
                            .child(
                                div()
                                    .text_size(tokens::TABLE_TEXT)
                                    .font_semibold()
                                    .text_color(if stackable {
                                        theme.foreground
                                    } else {
                                        theme.muted_foreground
                                    })
                                    .child(title),
                            )
                            .child(semantic_badge(
                                layer_label(desc.mode),
                                theme.muted_foreground,
                                cx,
                            ))
                            .when(stackable, |r| {
                                r.child(semantic_badge(tr::concurrent_badge(), theme.info, cx))
                            })
                            .child(stage_tag(desc.stage, cx)),
                    )
                    .child(hint(descriptor::description(desc), cx))
                    .when_some(url, |col, url| {
                        col.child(
                            div()
                                .text_size(tokens::CAPTION)
                                .text_color(theme.foreground)
                                .child(url),
                        )
                    }),
            )
            .children(copy)
            .child(div().flex_shrink_0().child(control))
    });
    data_table::table_card(cx)
        .child(
            data_table::table_header(cx)
                .child(div().flex_1().min_w_0().child(tr::layers_title()))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(tokens::CAPTION)
                        .font_normal()
                        .child(tr::matrix_axis_badge()),
                ),
        )
        .children(rows)
}

pub(super) fn review_warning(review: &Review) -> Option<String> {
    review.action.warning()
}

pub(super) fn cancel_listener(
    review: &Review,
    cx: &Context<ProxyFilterApp>,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    let weak = cx.weak_entity();
    let frame = review.source.frame;
    move |_, _, cx| {
        let _ = weak.update(cx, |app, cx| {
            let _ = frame;
            app.gate.invalidate();
            app.confirm = None;
            app.message(tr::cancelled());
            cx.notify();
        });
    }
}

pub(super) fn confirm_modal_actions(
    review: &Review,
    cx: &Context<ProxyFilterApp>,
) -> (&'static str, bool, Div) {
    let view = review.source;
    let (title, danger) = match &review.action {
        Action::Stop => (tr::stop(), true),
        Action::Pac => (tr::enable_pac(), false),
        Action::Rebind(_) => (tr::save(), false),
        Action::Start => (tr::start(), false),
        Action::Mixed => (tr::use_mixed(), false),
    };
    let buttons = h_flex()
        .justify_end()
        .gap_2()
        .items_center()
        .child(
            Button::new("cancel-engine")
                .text_label(common::cancel())
                .on_click(click(view, Event::Cancel, cx)),
        )
        .child({
            let btn = Button::new("confirm-engine")
                .text_label(tr::confirm_action())
                .on_click(click(view, Event::Confirm(review.clone()), cx));
            if danger {
                btn.danger()
            } else {
                btn.primary()
            }
        });
    (title, danger, buttons)
}

#[cfg(test)]
mod tests {
    use super::{layer_switch, LayerSwitch, View};
    use crate::ui::gate::Gate;
    use proxyfilter_core::{EngineMode, ImplementationStage::*};
    use proxyfilter_engine::EngineStatus;

    #[test]
    fn mixed_is_the_base_pac_stacks_on_it_and_reserved_layers_stay_off() {
        let view = |mode, granted| View {
            frame: Gate::default().frame(1),
            mode,
            granted,
            status: EngineStatus::Running,
        };
        let mixed = view(EngineMode::MixedInbound, false);
        let pac = view(EngineMode::SystemProxyPac, true);
        let unconfirmed = view(EngineMode::SystemProxyPac, false);
        for v in [mixed, pac, unconfirmed] {
            assert_eq!(
                layer_switch(EngineMode::MixedInbound, Real, v),
                LayerSwitch::Base
            );
            assert_eq!(
                layer_switch(EngineMode::Tun, PreRegisteredStub, v),
                LayerSwitch::Reserved
            );
        }
        let pac_on = |v| layer_switch(EngineMode::SystemProxyPac, Real, v);
        assert_eq!(pac_on(mixed), LayerSwitch::Optional { on: false });
        assert_eq!(pac_on(pac), LayerSwitch::Optional { on: true });
        // A PAC selection nobody confirmed is shown off until confirmed here.
        assert_eq!(pac_on(unconfirmed), LayerSwitch::Optional { on: false });
        // A layer that is not implemented never offers a working switch.
        assert_eq!(
            layer_switch(EngineMode::SystemProxyPac, PreRegisteredStub, pac),
            LayerSwitch::Reserved
        );
    }
}
