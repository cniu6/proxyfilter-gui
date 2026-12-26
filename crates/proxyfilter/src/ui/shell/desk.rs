//! Window-wide choices and gestures that belong to no single page: where the
//! navigation sits, how often the window refreshes, table columns, and the
//! edges being dragged.
use super::NavTab;
use crate::ui::prefs::{self, BandMode, NavPlace};
use crate::ui::table_prefs::{DialogSizes, TablePrefs};
use crate::ui::tokens;
use crate::ui::widgets::columns::{ColumnDrag, Natural};
use crate::ui::widgets::resizable::{DialogDrag, Spec};
use crate::ui::ProxyFilterApp;
use gpui_kit::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Where each header cell was last laid out, by table and column.
pub(in crate::ui) type HeaderCells =
    Rc<RefCell<HashMap<(&'static str, &'static str), Bounds<Pixels>>>>;

pub(in crate::ui) struct Desk {
    pub(in crate::ui) nav: NavPlace,
    pub(in crate::ui) band: BandMode,
    pub(in crate::ui) refresh_secs: u8,
    /// The user stopped refreshing for every page.
    pub(in crate::ui) paused: bool,
    ticks: u8,
    pub(in crate::ui) details: bool,
    pub(in crate::ui) details_width: Option<u16>,
    /// Live tables keep their row order while the pointer is on them.
    pub(in crate::ui) hold_order: bool,
    pub(in crate::ui) tables: TablePrefs,
    pub(in crate::ui) shortcuts_open: bool,
    pub(in crate::ui) column_drag: Option<ColumnDrag>,
    /// The details panel's left edge being dragged: pointer x and width then.
    pub(in crate::ui) details_drag: Option<(Pixels, Pixels)>,
    pub(in crate::ui) header_cells: HeaderCells,
    pub(in crate::ui) dialogs: DialogSizes,
    pub(in crate::ui) dialog_drag: Option<DialogDrag>,
    /// Where each sizable dialog was last laid out.
    pub(in crate::ui) dialog_bounds: Rc<RefCell<HashMap<&'static str, Size<Pixels>>>>,
    /// The window's content size, as of the frame being drawn.
    pub(in crate::ui) view: (f32, f32),
    /// The width each table that measures itself was last laid out at.
    rooms: Rc<RefCell<HashMap<&'static str, f32>>>,
    /// How far each table is scrolled sideways.
    across: RefCell<HashMap<&'static str, ScrollHandle>>,
    /// The widest each column of a live table has needed at one table width.
    steady: RefCell<HashMap<&'static str, (u32, Natural)>>,
}

impl Desk {
    pub(in crate::ui) fn new(saved: &prefs::UiPrefs) -> Self {
        Self {
            nav: saved.nav,
            band: saved.band,
            refresh_secs: saved.refresh_secs,
            paused: false,
            ticks: 0,
            details: saved.details,
            details_width: saved.details_width,
            hold_order: saved.hold_order,
            tables: saved.tables.clone(),
            shortcuts_open: false,
            column_drag: None,
            details_drag: None,
            header_cells: HeaderCells::default(),
            dialogs: saved.dialogs.clone(),
            dialog_drag: None,
            dialog_bounds: Rc::default(),
            view: (0., 0.),
            rooms: Rc::default(),
            across: RefCell::default(),
            steady: RefCell::default(),
        }
    }

    /// The size a dialog is drawn at; see [`Spec::size`].
    pub(in crate::ui) fn dialog_size(&self, spec: &Spec) -> (f32, Option<f32>) {
        spec.size(self.dialogs.get(spec.key).copied(), self.view)
    }

    /// The width `table` was last laid out at, or `guess` before that.
    pub(in crate::ui) fn room(&self, table: &'static str, guess: f32) -> f32 {
        self.rooms.borrow().get(table).copied().unwrap_or(guess)
    }

    /// Put this on the element whose width [`Desk::room`] should answer with.
    pub(in crate::ui) fn record_room(
        &self,
        table: &'static str,
    ) -> impl Fn(Bounds<Pixels>, &mut Window, &mut App) + 'static {
        let rooms = self.rooms.clone();
        move |bounds, window, _| {
            let width = f32::from(bounds.size.width);
            if rooms.borrow_mut().insert(table, width) != Some(width) {
                window.request_animation_frame();
            }
        }
    }

    /// The sideways scroll position of `table`.
    pub(in crate::ui) fn across(&self, table: &'static str) -> ScrollHandle {
        self.across.borrow_mut().entry(table).or_default().clone()
    }

    /// Columns of a table that changes every second widen with their content
    /// but do not narrow again, or they would twitch. A new table width starts
    /// over.
    pub(in crate::ui) fn steady(
        &self,
        table: &'static str,
        room: f32,
        mut natural: Natural,
    ) -> Natural {
        let mut steady = self.steady.borrow_mut();
        let kept = steady.entry(table).or_default();
        if kept.0 != room.to_bits() {
            *kept = (room.to_bits(), Natural::new());
        }
        for (key, width) in natural.iter_mut() {
            let seen = kept.1.entry(key).or_insert(*width);
            *seen = seen.max(*width);
            *width = *seen;
        }
        natural
    }

    pub(in crate::ui) fn details_width(&self) -> Pixels {
        self.details_width
            .map_or(tokens::SIDE_PANEL_W, |w| px(f32::from(w)))
    }

    /// One second passed. Whether the window takes a new sample now.
    fn due(&mut self, held: bool) -> bool {
        self.ticks = self.ticks.saturating_add(1);
        if self.paused || held || self.ticks < self.refresh_secs {
            return false;
        }
        self.ticks = 0;
        true
    }
}

impl ProxyFilterApp {
    /// Called every second. Holding Ctrl on the live pages keeps what is on
    /// screen readable, exactly as long as the key is down.
    pub(in crate::ui) fn refresh_due(&mut self, window: &Window) -> bool {
        let live = matches!(self.active_tab, NavTab::Overview | NavTab::Connections);
        let held = live && window.is_window_active() && window.modifiers().control;
        self.desk.due(held)
    }

    pub(in crate::ui) fn set_hold_order(&mut self, on: bool) {
        self.desk.hold_order = on;
        if !on {
            self.conn_view.release_order();
            self.port_lookup.clear_hover();
            self.conn_view.hovered = false;
            self.sync_conn_hold();
            self.rules_hovered = false;
            self.rules_frozen_hits = None;
            self.proxies_hovered = false;
            self.proxies_frozen_bytes = None;
        }
        self.save_ui_prefs();
    }

    pub(in crate::ui) fn set_refresh_secs(&mut self, secs: u8) {
        self.desk.refresh_secs = secs;
        self.desk.paused = false;
        self.save_ui_prefs();
    }

    pub(in crate::ui) fn set_nav_place(&mut self, place: NavPlace) {
        self.desk.nav = place;
        self.save_ui_prefs();
    }

    pub(in crate::ui) fn set_band(&mut self, mode: BandMode) {
        self.desk.band = mode;
        self.save_ui_prefs();
    }

    pub(in crate::ui) fn set_details(&mut self, shown: bool) {
        self.desk.details = shown;
        self.conn_view.menu_focus = false;
        self.save_ui_prefs();
    }

    /// Follow a column, panel or dialog edge while the button is down.
    pub(super) fn drag_edges(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) {
            self.end_edge_drag(cx);
            return;
        }
        if let Some(drag) = &self.desk.column_drag {
            let width = drag.width_at(event.position.x);
            self.desk
                .tables
                .set_width(drag.table, drag.column, Some(width));
            cx.notify();
        } else if let Some((start, width)) = self.desk.details_drag {
            self.desk.details_width = Some(details_width_at(width, start, event.position.x));
            cx.notify();
        } else if let Some(drag) = self.desk.dialog_drag {
            let size = drag.size_at(event.position, self.desk.view);
            self.desk.dialogs.insert(drag.key.to_owned(), size);
            cx.notify();
        }
    }

    pub(super) fn end_edge_drag(&mut self, cx: &mut Context<Self>) {
        let column = self.desk.column_drag.take().is_some();
        let panel = self.desk.details_drag.take().is_some();
        let dialog = self.desk.dialog_drag.take().is_some();
        if column || panel || dialog {
            self.save_ui_prefs();
            cx.notify();
        }
    }

    /// While an edge is held, follow the pointer wherever it goes, also over
    /// a dialog's backdrop, and keep the resize cursor.
    pub(super) fn edge_drag_tracker(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        let cursor = if let Some(drag) = self.desk.dialog_drag {
            drag.cursor()
        } else if self.desk.column_drag.is_some() {
            CursorStyle::ResizeColumn
        } else if self.desk.details_drag.is_some() {
            CursorStyle::ResizeLeftRight
        } else {
            return None;
        };
        let app = cx.weak_entity();
        let watch = canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                window.set_window_cursor_style(cursor);
                let moved = app.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ = moved.update(cx, |app, cx| app.drag_edges(event, cx));
                    }
                });
                let released = app.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                        let _ = released.update(cx, |app, cx| app.end_edge_drag(cx));
                    }
                });
            },
        );
        Some(watch.absolute().size_0())
    }
}

fn details_width_at(width: Pixels, start: Pixels, x: Pixels) -> u16 {
    let (low, high) = (*prefs::DETAILS_W.start(), *prefs::DETAILS_W.end());
    let base = f32::from(width);
    let fallback = if base.is_finite() {
        base
    } else {
        f32::from(low)
    };
    let delta = f32::from(start - x);
    let wanted = if delta.is_finite() {
        base + delta
    } else {
        fallback
    };
    let target = if wanted.is_finite() { wanted } else { fallback };
    target.clamp(f32::from(low), f32::from(high)).round() as u16
}

#[cfg(test)]
mod tests {
    use super::{details_width_at, Desk};
    use crate::ui::prefs::UiPrefs;
    use gpui_kit::px;

    #[test]
    fn non_finite_details_drag_keeps_current_width() {
        assert_eq!(details_width_at(px(360.), px(800.), px(760.)), 400);
        assert_eq!(details_width_at(px(360.), px(800.), px(f32::NAN)), 360);
        assert_eq!(details_width_at(px(360.), px(800.), px(f32::INFINITY)), 360);
    }

    #[test]
    fn a_slower_interval_skips_seconds_and_a_pause_skips_them_all() {
        let mut desk = Desk::new(&UiPrefs {
            refresh_secs: 2,
            ..UiPrefs::default()
        });
        let taken: Vec<bool> = (0..4).map(|_| desk.due(false)).collect();
        assert_eq!(taken, [false, true, false, true]);
        assert!(!desk.due(true) && !desk.due(true), "held");
        assert!(
            desk.due(false),
            "released: the overdue sample comes at once"
        );
        desk.paused = true;
        assert!((0..5).all(|_| !desk.due(false)));
    }
}
