//! Rule-list screen state: selection, expansion, pickers and the table's
//! scroll position. Fields are `pub(super)` so every `rules::*` sibling keeps
//! the access it had when the struct lived in `rules.rs`.
use super::{action_popover, batch_popovers, model, pickers};
use crate::i18n::rules as tr;
use crate::ui::{fields::Field, ProxyFilterApp};
use gpui_kit::component::input::InputEvent;
use gpui_kit::*;
use proxyfilter_core::TransportProtocol;
use std::cell::Cell;
use std::rc::Rc;

/// At most one floating popover may be open on the rules page at any moment.
pub(super) enum RulePopover {
    Action(action_popover::State),
    BatchGroup(batch_popovers::GroupState),
    BatchTags(batch_popovers::TagsState),
    GroupManage(batch_popovers::ManageState),
}

impl RulePopover {
    fn refresh_language(&self, window: &mut Window, cx: &mut App) {
        match self {
            Self::Action(s) => s.refresh_language(window, cx),
            Self::BatchGroup(s) => s.refresh_language(window, cx),
            Self::BatchTags(s) => s.refresh_language(window, cx),
            Self::GroupManage(s) => s.refresh_language(window, cx),
        }
    }
}

/// The visible surface can change without dropping any draft or field entities.
pub(in crate::ui) struct Screen {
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
    pub(super) target_filter: Option<String>,
    pub(super) tag_filter: Option<String>,
    pub(super) popover: Option<RulePopover>,
    pub(super) search: Field,
    _search_sub: Subscription,
}

impl Screen {
    pub(in crate::ui) fn new(window: &mut Window, cx: &mut Context<ProxyFilterApp>) -> Self {
        let search = Field::new("", tr::search_all, window, cx);
        let entity = search.entity();
        let _search_sub = cx.subscribe(&entity, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            editor: None,
            alternate: ScrollHandle::new(),
            connections: pickers::connections::ConnPicker::new(window, cx),
            preview: false,
            scroll: UniformListScrollHandle::new(),
            table_width: Rc::new(Cell::new(px(0.))),
            selected: None,
            proto: TransportProtocol::Any,
            target_filter: None,
            tag_filter: None,
            popover: None,
            search,
            _search_sub,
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
        self.popover = None;
    }

    pub(in crate::ui) fn forget(&mut self, id: &str) {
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
        if let Some(popover) = &self.popover {
            popover.refresh_language(window, cx);
        }
    }

    pub(in crate::ui) fn reset_after_profile_switch(&mut self) {
        self.selected = None;
        self.preview = false;
        self.target_filter = None;
        self.tag_filter = None;
        self.popover = None;
        self.connections.dismiss();
    }
}
