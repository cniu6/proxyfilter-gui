//! The drag that finds a window: press the button, move onto a window,
//! release. See `system::window_pick` for what each system can report.
use super::{window, ProcModalState};
use crate::i18n::rules::programs as tr;
use crate::system::window_pick::{Availability, Finder, PickedWindow, Under};
use crate::ui::tokens::{BODY, CONTROL_H, ROW_RADIUS};
use crate::ui::widgets::label::label;
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{h_flex, theme::ActiveTheme, tooltip::Tooltip, Icon, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_engine::lookup_process;
use std::time::Duration;

/// How often the window under the pointer is looked up during a drag.
const POLL: Duration = Duration::from_millis(30);
/// Polls to wait for Escape to be let go.
const ESCAPE_WAIT: usize = 30;

/// A drag in progress. Its native side lives in the polling task, so the
/// window calls it makes never run inside an update of this app.
pub(super) struct Drag {
    id: u64,
}

/// How a drag ended.
enum Outcome {
    /// Pressed and released in place.
    Click,
    Released(Under),
    /// Escape, or the dialog was closed.
    Cancelled,
    /// The system refused access to its windows.
    Unavailable,
}

fn rgb(color: Hsla) -> u32 {
    let color: Rgba = color.into();
    let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u32;
    (byte(color.r) << 16) | (byte(color.g) << 8) | byte(color.b)
}

/// Press and drag from anywhere in the main window: the picker opens on its
/// window tab and the drag starts at once, so releasing over a program ends
/// with that program ticked. A plain click leaves the picker open to try there.
pub(in crate::ui) fn find_window(
    app: &mut ProxyFilterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    app.open_program_picker(
        super::ProcModalTarget::QuickCreate,
        super::Source::Window,
        Vec::new(),
        window,
        cx,
    );
    begin(app, window, cx);
}

fn begin(app: &mut ProxyFilterApp, window: &mut Window, cx: &mut Context<ProxyFilterApp>) {
    let accent = rgb(cx.theme().primary);
    let Some(modal) = &mut app.proc_modal else {
        return;
    };
    if modal.access != Availability::Ready || modal.drag.is_some() {
        return;
    }
    app.proc_modal_epoch = app.proc_modal_epoch.wrapping_add(1);
    let id = app.proc_modal_epoch;
    modal.drag = Some(Drag { id });
    // Escape must reach the dialog while the pointer is elsewhere.
    app.overlay_focus.focus(window, cx);
    cx.notify();
    cx.spawn_in(window, async move |weak, cx| {
        let finder = cx
            .update(|window, _| Finder::begin(window, accent))
            .ok()
            .flatten();
        let outcome = match finder {
            Some(finder) => follow(finder, id, &weak, cx).await,
            None => Outcome::Unavailable,
        };
        let _ = weak.update_in(cx, |app, window, cx| finish(app, id, outcome, window, cx));
    })
    .detach();
}

/// Poll until the button is released. Consumes the finder, so the frame is
/// gone and our window is back before the result is shown.
async fn follow(
    mut finder: Finder,
    id: u64,
    weak: &WeakEntity<ProxyFilterApp>,
    cx: &mut AsyncWindowContext,
) -> Outcome {
    loop {
        cx.background_executor().timer(POLL).await;
        // Read the button first: once it is up, the pointer has stopped
        // choosing and the window below it is the answer.
        let held = finder.button_held();
        let dragging = finder.dragging();
        let alive = weak
            .update(cx, |app, _| {
                app.proc_modal
                    .as_ref()
                    .and_then(|m| m.drag.as_ref())
                    .is_some_and(|drag| drag.id == id)
            })
            .unwrap_or(false);
        if finder.escape_pressed() {
            // Our dialog may see the same key press. It must find the drag
            // still there, or it would take the key as "close the dialog".
            finder.mark(None);
            for _ in 0..ESCAPE_WAIT {
                if !finder.escape_pressed() {
                    break;
                }
                cx.background_executor().timer(POLL).await;
            }
            return Outcome::Cancelled;
        }
        if !alive {
            return Outcome::Cancelled;
        }
        if !dragging {
            if held {
                continue;
            }
            return Outcome::Click;
        }
        let under = finder.under_pointer();
        if !held {
            return Outcome::Released(under);
        }
        finder.mark(match &under {
            Under::Window(target) => Some(target.frame),
            Under::Own | Under::Nothing => None,
        });
    }
}

fn finish(
    app: &mut ProxyFilterApp,
    id: u64,
    outcome: Outcome,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    // Another drag or another dialog may have started since.
    let ours = app
        .proc_modal
        .as_mut()
        .and_then(|modal| modal.drag.take_if(|drag| drag.id == id))
        .is_some();
    if !ours {
        return;
    }
    match outcome {
        Outcome::Released(Under::Window(PickedWindow { pid, title, .. })) => {
            if lookup_process(pid).is_some() {
                window::show_family(app, pid, Some(title), window, cx);
            } else {
                app.warn(tr::target_nothing());
            }
        }
        Outcome::Released(Under::Own) => app.warn(tr::target_own()),
        Outcome::Released(Under::Nothing) => app.warn(tr::target_nothing()),
        Outcome::Click => app.message(tr::target_hint()),
        Outcome::Unavailable => app.warn(tr::target_failed()),
        Outcome::Cancelled => {}
    }
    cx.notify();
}

/// Escape while dragging gives up the drag but keeps the dialog.
pub(super) fn cancel(modal: &mut ProcModalState) -> bool {
    modal.drag.take().is_some()
}

/// The drag handle. It acts on press, unlike a button, which waits for the
/// release that here happens over another program.
pub(super) fn handle(modal: &ProcModalState, cx: &Context<ProxyFilterApp>) -> AnyElement {
    let theme = cx.theme();
    let ready = modal.access == Availability::Ready;
    let active = modal.drag.is_some();
    let tip = if ready {
        tr::target_tooltip()
    } else {
        tr::wayland_detail()
    };
    let primary = theme.primary;
    h_flex()
        .id("program-window-target")
        .role(Role::Button)
        .aria_label(tr::target_button())
        .aria_description(tip)
        .flex_shrink_0()
        .h(CONTROL_H)
        .items_center()
        .gap_1p5()
        .px_3()
        .rounded(ROW_RADIUS)
        .border_1()
        .text_size(BODY)
        .map(|b| {
            if !ready {
                b.border_color(theme.border)
                    .text_color(theme.muted_foreground)
                    .opacity(0.6)
            } else if active {
                b.border_color(primary)
                    .bg(primary)
                    .text_color(theme.primary_foreground)
            } else {
                b.border_color(primary.opacity(0.55))
                    .bg(primary.opacity(0.10))
                    .text_color(primary)
                    .cursor_grab()
                    .hover(move |s| s.bg(primary.opacity(0.18)))
            }
        })
        .child(Icon::new(AssetIcon::Crosshair).with_size(px(15.)))
        .child(label(tr::target_button()).text_size(BODY))
        .when(!active, |b| {
            b.tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
        })
        .when(ready, |b| {
            b.on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    begin(this, window, cx);
                    cx.stop_propagation();
                }),
            )
        })
        .into_any_element()
}
