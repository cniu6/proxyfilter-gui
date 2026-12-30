//! The interface zoom: a slider from 10% to 200% in steps of 10.
//!
//! The zoom is applied when the slider is let go, not while it is dragged:
//! zooming moves the slider itself, which would run away from the pointer.

use crate::i18n::settings as tr;
use crate::ui::components::setting_icon_row;
use crate::ui::tokens::{BODY, CAPTION};
use crate::ui::{zoom, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    slider::{Slider, SliderEvent, SliderState},
    v_flex, ActiveTheme, Disableable, StyledExt,
};
use gpui_kit::*;

/// The keys that go back to the default zoom (90%), as the setting names them.
pub(super) const RESET_KEY: &str = if cfg!(target_os = "macos") {
    "⌘0"
} else {
    "Ctrl+0"
};

/// The slider's state, standing at the saved percentage.
pub(in crate::ui) fn scale_slider(percent: u16, cx: &mut App) -> Entity<SliderState> {
    cx.new(|_| {
        SliderState::new()
            .min(f32::from(zoom::MIN))
            .max(f32::from(zoom::MAX))
            .step(f32::from(zoom::STEP))
            .default_value(f32::from(percent))
    })
}

/// The percentage the thumb stands on.
fn thumb(state: &Entity<SliderState>, cx: &App) -> u16 {
    zoom::snap(state.read(cx).value().end().round() as u16)
}

impl ProxyFilterApp {
    pub(in crate::ui) fn on_scale_slider(
        &mut self,
        slider: &Entity<SliderState>,
        event: &SliderEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            // Only the figure beside the slider follows the drag.
            SliderEvent::Change(_) => cx.notify(),
            SliderEvent::Release(_) => {
                let percent = thumb(slider, cx);
                self.set_ui_scale(percent, window, cx);
            }
        }
    }

    /// Stand the thumb on the zoom in force, after it changed elsewhere.
    pub(in crate::ui) fn sync_scale_slider(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let percent = f32::from(self.ui_scale);
        self.scale_slider
            .update(cx, |slider, cx| slider.set_value(percent, window, cx));
    }
}

pub(super) fn row(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let shown = thumb(&app.scale_slider, cx);
    let theme = cx.theme();
    let ends = h_flex()
        .justify_between()
        .text_size(CAPTION)
        .text_color(theme.muted_foreground)
        .child(format!("{}%", zoom::MIN))
        .child(format!("{}%", zoom::MAX));
    let track = v_flex()
        .w(px(220.))
        .child(
            Slider::new(&app.scale_slider)
                .bg(theme.primary)
                .accessibility_label(tr::ui_scale()),
        )
        .child(ends);
    let figure = h_flex()
        .w(px(52.))
        .justify_center()
        .rounded(px(6.))
        .py_1()
        .bg(theme.primary.opacity(0.12))
        .text_size(BODY)
        .font_semibold()
        .text_color(theme.primary)
        .child(format!("{shown}%"));
    let reset = Button::new("settings-ui-scale-reset")
        .ghost()
        .icon(AssetIcon::RefreshCcw)
        .accessibility_label(tr::ui_scale_reset())
        .tooltip(tr::ui_scale_reset())
        .disabled(app.ui_scale == zoom::DEFAULT)
        .on_click(cx.listener(|app, _, window, cx| {
            app.set_ui_scale(zoom::DEFAULT, window, cx);
        }));
    let control = h_flex()
        .items_center()
        .gap_3()
        .child(track)
        .child(figure)
        .child(reset);
    setting_icon_row(
        AssetIcon::SlidersHorizontal,
        tr::ui_scale(),
        tr::ui_scale_summary(RESET_KEY),
        control,
        cx,
    )
}
