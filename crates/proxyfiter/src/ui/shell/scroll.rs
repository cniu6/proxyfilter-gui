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
                    .child(div().flex_none().min_h_full().p(inset).child(body)),
            )
            .vertical_scrollbar(handle)
    }
}

#[cfg(test)]
mod tests {
    use super::{NavTab, PageScrolls};
    use gpui_kit::{point, px};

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
