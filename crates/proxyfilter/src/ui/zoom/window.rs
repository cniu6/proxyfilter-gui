//! A system window seen through the zoom: sizes and positions that are inside
//! the window are divided by it on the way in and multiplied on the way out.
//! The window's place and size on the screen stay in system pixels, so saved
//! window geometry is not affected.
//!
//! As for the platform, every method is forwarded; check the list when GPUI is
//! upgraded.

use super::forward::forward;
use super::{factor, units};
use futures_channel::oneshot;
use gpui_kit::*;
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle,
};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

pub(super) struct ZoomWindow(pub(super) Box<dyn PlatformWindow>);

impl HasWindowHandle for ZoomWindow {
    fn window_handle(&self) -> std::result::Result<WindowHandle<'_>, HandleError> {
        HasWindowHandle::window_handle(&*self.0)
    }
}

impl HasDisplayHandle for ZoomWindow {
    fn display_handle(&self) -> std::result::Result<DisplayHandle<'_>, HandleError> {
        HasDisplayHandle::display_handle(&*self.0)
    }
}

fn zoomed_insets(mut insets: WindowInsets) -> WindowInsets {
    let by = 1. / factor();
    insets.safe_area = insets.safe_area.map(|v| units::length(*v, by));
    insets.ime = insets.ime.map(|v| units::length(*v, by));
    insets.corner_radii = insets.corner_radii.map(|v| units::length(*v, by));
    insets
}

#[rustfmt::skip]
impl PlatformWindow for ZoomWindow {
    // Inside the window: converted.
    fn bounds(&self) -> Bounds<Pixels> {
        // The origin is a place on the screen; only the size is the app's.
        let bounds = self.0.bounds();
        Bounds { origin: bounds.origin, size: units::extent(bounds.size, 1. / factor()) }
    }
    fn content_size(&self) -> Size<Pixels> {
        units::extent(self.0.content_size(), 1. / factor())
    }
    fn visual_viewport_bounds(&self) -> Bounds<Pixels> {
        units::area(self.0.visual_viewport_bounds(), 1. / factor())
    }
    fn resize(&mut self, size: Size<Pixels>) {
        self.0.resize(units::extent(size, factor()));
    }
    fn scale_factor(&self) -> f32 {
        self.0.scale_factor() * factor()
    }
    fn mouse_position(&self) -> Point<Pixels> {
        units::position(self.0.mouse_position(), 1. / factor())
    }
    fn on_input(&self, mut callback: Box<dyn FnMut(PlatformInput) -> DispatchEventResult>) {
        self.0.on_input(Box::new(move |event| callback(units::input(event, factor()))));
    }
    fn on_resize(&self, mut callback: Box<dyn FnMut(Size<Pixels>, f32)>) {
        self.0.on_resize(Box::new(move |size, scale| {
            callback(units::extent(size, 1. / factor()), scale * factor())
        }));
    }
    fn update_ime_position(&self, bounds: Bounds<Pixels>) {
        self.0.update_ime_position(units::area(bounds, factor()));
    }
    fn on_hit_test_native_view(&self, mut callback: Box<dyn FnMut(Point<Pixels>) -> Option<NativeViewId>>) {
        self.0.on_hit_test_native_view(Box::new(move |position| {
            callback(units::position(position, 1. / factor()))
        }));
    }
    fn show_window_menu(&self, position: Point<Pixels>) {
        self.0.show_window_menu(units::position(position, factor()));
    }
    fn set_client_inset(&self, inset: Pixels) {
        self.0.set_client_inset(units::length(inset, factor()));
    }
    fn set_client_corner_radii(&self, radii: Corners<Pixels>) {
        self.0.set_client_corner_radii(radii.map(|v| units::length(*v, factor())));
    }
    fn set_input_region(&self, region: Option<&[Bounds<Pixels>]>) {
        let region: Option<Vec<_>> =
            region.map(|areas| areas.iter().map(|a| units::area(*a, factor())).collect());
        self.0.set_input_region(region.as_deref());
    }
    fn set_exclusive_zone(&self, zone: Pixels) {
        self.0.set_exclusive_zone(units::length(zone, factor()));
    }
    fn insets(&self) -> WindowInsets {
        zoomed_insets(self.0.insets())
    }
    fn on_insets_changed(&self, mut callback: Box<dyn FnMut(WindowInsets)>) {
        self.0.on_insets_changed(Box::new(move |insets| callback(zoomed_insets(insets))));
    }

    // Methods the macro cannot spell.
    fn set_input_handler(&mut self, input_handler: PlatformInputHandler) {
        self.0.set_input_handler(input_handler);
    }
    fn take_input_handler(&mut self) -> Option<PlatformInputHandler> {
        self.0.take_input_handler()
    }
    fn set_text_input_configuration(&mut self, configuration: TextInputConfiguration) {
        self.0.set_text_input_configuration(configuration);
    }
    fn set_title(&mut self, title: &str) {
        self.0.set_title(title);
    }
    fn set_edited(&mut self, edited: bool) {
        self.0.set_edited(edited);
    }
    fn set_app_id(&mut self, app_id: &str) {
        self.0.set_app_id(app_id);
    }
    fn map_window(&mut self) -> anyhow::Result<()> {
        self.0.map_window()
    }
    unsafe fn attach_native_view(
        &self,
        id: NativeViewId,
        view: std::ptr::NonNull<std::ffi::c_void>,
    ) -> Option<Box<dyn std::any::Any>> {
        // SAFETY: the caller's promise about `view` is passed on unchanged.
        unsafe { self.0.attach_native_view(id, view) }
    }
    #[cfg(target_os = "windows")]
    fn get_raw_handle(&self) -> gpui_windows::Win32::Foundation::HWND {
        self.0.get_raw_handle()
    }

    // Everything else is on the screen, or has no size at all.
    forward! {
        fn is_maximized(&self) -> bool;
        fn window_bounds(&self) -> WindowBounds;
        fn on_visual_viewport_changed(&self, callback: Box<dyn FnMut()>);
        fn prepare_frame(&self) -> bool;
        fn appearance(&self) -> WindowAppearance;
        fn display(&self) -> Option<Rc<dyn PlatformDisplay>>;
        fn modifiers(&self) -> Modifiers;
        fn capslock(&self) -> Capslock;
        fn prompt(&self, level: PromptLevel, msg: &str, detail: Option<&str>, answers: &[PromptButton]) -> Option<oneshot::Receiver<usize>>;
        fn activate(&self);
        fn request_attention(&self);
        fn is_active(&self) -> bool;
        fn visibility(&self) -> WindowVisibility;
        fn is_hovered(&self) -> bool;
        fn background_appearance(&self) -> WindowBackgroundAppearance;
        fn set_background_appearance(&self, background_appearance: WindowBackgroundAppearance);
        fn minimize(&self);
        fn zoom(&self);
        fn toggle_fullscreen(&self);
        fn is_fullscreen(&self) -> bool;
        fn debug_state(&self) -> serde_json::Value;
        fn frame_waker(&self) -> Option<Rc<dyn Fn()>>;
        fn on_request_frame(&self, callback: Box<dyn FnMut(RequestFrameOptions)>);
        fn on_active_status_change(&self, callback: Box<dyn FnMut(bool)>);
        fn on_visibility_change(&self, callback: Box<dyn FnMut(WindowVisibility)>);
        fn on_hover_status_change(&self, callback: Box<dyn FnMut(bool)>);
        fn on_moved(&self, callback: Box<dyn FnMut()>);
        fn on_display_changed(&self, callback: Box<dyn FnMut()>);
        fn on_should_close(&self, callback: Box<dyn FnMut() -> bool>);
        fn on_hit_test_window_control(&self, callback: Box<dyn FnMut() -> Option<WindowControlArea>>);
        fn on_close(&self, callback: Box<dyn FnOnce()>);
        fn set_focused_native_view(&self, id: Option<NativeViewId>);
        fn on_native_view_focused(&self, callback: Box<dyn FnMut(NativeViewId)>);
        fn on_key_down_before_native_view(&self, callback: Box<dyn FnMut(KeyDownEvent) -> bool>);
        fn on_appearance_changed(&self, callback: Box<dyn FnMut()>);
        fn on_button_layout_changed(&self, callback: Box<dyn FnMut()>);
        fn draw(&self, scene: &Scene);
        fn schedule_frame(&self);
        fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas>;
        fn is_subpixel_rendering_supported(&self) -> bool;
        fn get_title(&self) -> String;
        fn tabbed_windows(&self) -> Option<Vec<SystemWindowTab>>;
        fn tab_bar_visible(&self) -> bool;
        fn set_document_path(&self, path: Option<&Path>);
        fn can_preview_files(&self) -> bool;
        fn preview_file(&self, path: &Path, dismiss_keystrokes: Vec<KeybindingKeystroke>);
        fn toggle_simple_fullscreen(&self);
        fn is_simple_fullscreen(&self) -> bool;
        #[cfg(target_os = "macos")]
        fn set_traffic_light_position(&self, position: Point<Pixels>);
        #[cfg(target_os = "macos")]
        fn set_native_titlebar_visibility(&self, visible: bool);
        fn show_character_palette(&self);
        fn titlebar_double_click(&self, is_resizable: bool, is_minimizable: bool);
        fn on_move_tab_to_new_window(&self, callback: Box<dyn FnMut()>);
        fn on_merge_all_windows(&self, callback: Box<dyn FnMut()>);
        fn on_select_previous_tab(&self, callback: Box<dyn FnMut()>);
        fn on_select_next_tab(&self, callback: Box<dyn FnMut()>);
        fn on_toggle_tab_bar(&self, callback: Box<dyn FnMut()>);
        fn merge_all_windows(&self);
        fn move_tab_to_new_window(&self);
        fn toggle_window_tab_overview(&self);
        fn set_tabbing_identifier(&self, identifier: Option<String>);
        fn native_window_state(&self) -> Option<Vec<u8>>;
        fn restore_native_window_state(&self, state: &[u8]);
        fn inner_window_bounds(&self) -> WindowBounds;
        fn request_decorations(&self, decorations: WindowDecorations);
        fn start_window_move(&self);
        fn can_start_external_drag(&self) -> bool;
        fn start_external_drag(&self, payload: &ExternalDragPayload) -> bool;
        fn start_window_resize(&self, edge: ResizeEdge);
        fn window_decorations(&self) -> Decorations;
        fn window_controls(&self) -> WindowControls;
        fn gpu_specs(&self) -> Option<GpuSpecs>;
        fn set_back_handler(&self, callback: Box<dyn FnMut()>);
        fn set_back_enabled(&self, enabled: bool);
        fn show_soft_keyboard(&self);
        fn hide_soft_keyboard(&self);
        fn text_input_state_changed(&self, change: TextInputStateChange);
        fn play_system_bell(&self);
        fn a11y_init(&self, callbacks: A11yCallbacks);
        fn a11y_tree_update(&self, tree_update: gpui_kit::accesskit::TreeUpdate);
        fn a11y_update_window_bounds(&self);
    }
}
