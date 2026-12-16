//! Rule-list screen state: selection, expansion, pickers and the table's
//! scroll position. Fields are `pub(super)` so every `rules::*` sibling keeps
//! the access it had when the struct lived in `rules.rs`.
use super::{model, pickers};
use crate::i18n::rules as tr;
use crate::ui::{fields::Field, ProxyFilterApp};
use gpui_kit::component::input::InputEvent;
use gpui_kit::*;
use proxyfilter_core::TransportProtocol;
use std::cell::Cell;
use std::rc::Rc;

/// The visible surface can change without dropping any draft or field entities.
pub(in crate::ui) struct Screen {
    expanded: Option<String>,
    pub(super) editor: Option<model::Page>,
    pub(super) alternate: ScrollHandle,
    pub(super) connections: pickers::connections::ConnPicker,
    pub(super) preview: bool,
    /// Scroll position of the virtual rules table; a saved or moved rule is
    /// scrolled into view instead of turning to its page.
    pub(super) scroll: UniformListScrollHandle,
    /// Measured outer width of the rules table so drag previews match the full row.
    pub(super) table_width: Rc<Cell<Pixels>>,
    pub(super) selected: Option<String>,
    pub(super) proto: TransportProtocol,
    pub(super) search: Field,
    // Held only for its Drop side effect: it keeps the search subscription alive.
    #[allow(dead_code)]
    search_sub: Subscription,
}

impl Screen {
    pub(in crate::ui) fn new(window: &mut Window, cx: &mut Context<ProxyFilterApp>) -> Self {
        let search = Field::new("", tr::search_all, window, cx);
        let entity = search.entity();
        let search_sub = cx.subscribe(&entity, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            expanded: None,
            editor: None,
            alternate: ScrollHandle::new(),
            connections: pickers::connections::ConnPicker::new(window, cx),
            preview: false,
            scroll: UniformListScrollHandle::new(),
            table_width: Rc::new(Cell::new(px(0.))),
            selected: None,
            proto: TransportProtocol::Any,
            search,
            search_sub,
        }
    }

    /// The rule highlighted in the saved list, used by 「紧随选中」 placement.
    pub(in crate::ui) fn selected_id(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    /// Every picker drops its metadata and invalidates late reads: leaving
    /// the page, opening or closing the editor all land here.
    pub(in crate::ui) fn clear_pickers(&mut self) {
        self.connections.dismiss();
    }

    pub(in crate::ui) fn forget(&mut self, id: &str) {
        if self.expanded.as_deref() == Some(id) {
            self.expanded = None;
        }
        if self.selected.as_deref() == Some(id) {
            self.selected = None;
        }
    }

    /// A profile switch replaces every rule; drop list selection, expansion
    /// and the saved-rules preview so stale rows cannot be acted on.
    /// Back to the first rule, e.g. after a filter change or a new profile.
    pub(in crate::ui) fn scroll_to_top(&self) {
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    pub(in crate::ui) fn refresh_language(&self, window: &mut Window, cx: &mut App) {
        self.search.refresh(window, cx);
    }

    pub(in crate::ui) fn reset_after_profile_switch(&mut self) {
        self.selected = None;
        self.expanded = None;
        self.preview = false;
        self.connections.dismiss();
    }
}
