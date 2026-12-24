//! Keeps the rows of a live table in their places while the pointer is on it:
//! figures go on updating, and the table sorts anew once the pointer leaves.
use gpui_kit::*;
use std::collections::HashMap;
use std::hash::Hash;
use std::rc::Rc;

/// Reports the pointer coming over the area this fills and leaving it, also
/// when it leaves the window in one move, which an element's own hover never
/// hears. `inside` is what the last report said; the parent must be the area.
pub(crate) fn pointer_watch(
    inside: bool,
    changed: impl Fn(bool, &mut App) + 'static,
) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let area = bounds.intersect(&window.content_mask().bounds);
            let changed = Rc::new(changed);
            let moved = changed.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && area.contains(&event.position) != inside {
                    moved(!inside, cx);
                }
            });
            window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && inside {
                    changed(false, cx);
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The order on screen when the hold began, by row key.
pub(crate) struct Hold<K> {
    order: Option<Vec<K>>,
}

impl<K> Default for Hold<K> {
    fn default() -> Self {
        Self { order: None }
    }
}

impl<K: Eq + Hash> Hold<K> {
    pub(crate) fn held(&self) -> bool {
        self.order.is_some()
    }

    /// Note the order on screen. A hold that already runs keeps its own.
    pub(crate) fn start(&mut self, order: impl FnOnce() -> Vec<K>) {
        if self.order.is_none() {
            self.order = Some(order());
        }
    }

    /// Let go; `true` if there was something to let go of.
    pub(crate) fn release(&mut self) -> bool {
        self.order.take().is_some()
    }

    /// Put rows back where they were. Rows that arrived since come last, in the
    /// order given, so nothing under the pointer moves.
    pub(crate) fn apply<T>(&self, rows: &mut [T], key: impl Fn(&T) -> &K) {
        let Some(order) = &self.order else {
            return;
        };
        let place: HashMap<&K, usize> = order.iter().zip(0..).collect();
        rows.sort_by_key(|row| place.get(key(row)).copied().unwrap_or(usize::MAX));
    }
}

#[cfg(test)]
mod tests {
    use super::Hold;

    #[test]
    fn rows_keep_their_places_and_new_ones_come_last() {
        let mut hold = Hold::default();
        hold.start(|| vec![1, 3, 7, 5]);
        hold.start(|| vec![5, 7]);
        // 3 has gone, 9 and 2 are new.
        let mut rows = [5, 9, 1, 2, 7];
        hold.apply(&mut rows, |id| id);
        assert_eq!(rows, [1, 7, 5, 9, 2]);
        assert!(hold.release());
        assert!(!hold.release());
        let mut rows = [5, 9, 1];
        hold.apply(&mut rows, |id| id);
        assert_eq!(rows, [5, 9, 1]);
    }
}
