//! A single scrollbar call site must not share an offset across different tabs.
use super::NavTab;
use gpui_kit::component::{scroll::ScrollableElement, v_flex};
use gpui_kit::*;
use std::collections::HashMap;

/// Explicit handles outlive the rendered page. `Scrollable`'s keyed state only
/// lives for consecutive frames and cannot restore a tab after navigating away.
#[derive(Default)]
pub(in crate::ui) struct PageScrolls(HashMap<NavTab, ScrollHandle>);

impl PageScrolls {
    fn handle(&mut self, tab: NavTab) -> &ScrollHandle {
        self.0.entry(tab).or_default()
    }

    /// Return to the top when opening a new subpage inside the same scroll host.
    pub(in crate::ui) fn reset(&mut self, tab: NavTab) {
        self.handle(tab).set_offset(point(px(0.), px(0.)));
    }

    /// Preserve the list position when switching to or from a temporary editor.
    pub(in crate::ui) fn swap_viewport(&mut self, tab: NavTab, alternate: &mut ScrollHandle) {
        std::mem::swap(self.0.entry(tab).or_default(), alternate);
    }

    pub(super) fn wrap(
        &mut self,
        tab: NavTab,
        inset: Pixels,
        body: AnyElement,
    ) -> impl IntoElement {
        let handle = self.handle(tab);
        v_flex()
            .id(("page", tab as usize))
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(
                v_flex()
                    .id("viewport")
                    .size_full()
                    .min_h_0()
                    .track_scroll(handle)
                    .overflow_y_scroll()
                    .restrict_scroll_to_axis()
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex_none()
                            .min_h_full()
                            .p(inset)
                            .child(body),
                    ),
            )
            .vertical_scrollbar(handle)
    }

    /// Table pages fill the viewport instead of scrolling as a whole: their
    /// toolbar stays put and the dense table scrolls its own rows.
    pub(super) fn fill(tab: NavTab, inset: Pixels, body: AnyElement) -> impl IntoElement {
        v_flex()
            .id(("page-fill", tab as usize))
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .p(inset)
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::{NavTab, PageScrolls};
    use gpui_kit::{point, px};

    #[test]
    fn a_draft_and_its_saved_list_can_restore_independent_offsets() {
        let mut pages = PageScrolls::default();
        let mut alternate = gpui_kit::ScrollHandle::new();
        let tab = NavTab::Rules;
        pages.handle(tab).set_offset(point(px(0.), px(-320.)));
        pages.swap_viewport(tab, &mut alternate);
        assert_eq!(pages.handle(tab).offset().y, px(0.));
        pages.handle(tab).set_offset(point(px(0.), px(-55.)));
        pages.swap_viewport(tab, &mut alternate);
        assert_eq!(pages.handle(tab).offset().y, px(-320.));
        pages.swap_viewport(tab, &mut alternate);
        assert_eq!(pages.handle(tab).offset().y, px(-55.));
    }

    #[test]
    fn overview_and_listener_restore_their_own_scroll_offsets() {
        let mut pages = PageScrolls::default();
        let overview = NavTab::Overview;
        let listener = NavTab::Engines;
        pages.handle(overview).set_offset(point(px(0.), px(-300.)));
        assert_eq!(pages.handle(listener).offset().y, px(0.));
        pages.handle(listener).set_offset(point(px(0.), px(-80.)));
        assert_eq!(pages.handle(overview).offset().y, px(-300.));
        assert_eq!(pages.handle(listener).offset().y, px(-80.));
        assert_eq!(pages.handle(NavTab::Rules).offset().y, px(0.));
    }
}
