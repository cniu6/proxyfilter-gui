//! Rule-list screen state: selection, expansion, pickers and the table's
//! scroll position. Fields are `pub(super)` so every `rules::*` sibling keeps
//! the access it had when the struct lived in `rules.rs`.
use super::{action_popover, batch_popovers, model};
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

/// A rule list popover set aside while the node page is visited.
pub(in crate::ui) struct StashedPopover(Option<RulePopover>);

/// The conditions of the selected rule being edited in its details.
#[derive(Debug, Clone, Copy, Default)]
pub(in crate::ui) struct InlineFields {
    pub(super) apps: bool,
    pub(super) hosts: bool,
    pub(super) ports: bool,
}

/// The visible surface can change without dropping any draft or field entities.
pub(in crate::ui) struct Screen {
    pub(super) editor: Option<model::Page>,
    pub(super) alternate: ScrollHandle,
    pub(super) preview: bool,
    /// Scroll position of the virtual rules table; a saved or moved rule is
    /// scrolled into view instead of turning to its page.
    pub(super) scroll: UniformListScrollHandle,
    /// Measured outer width of the rules table so drag previews match the full row.
    pub(super) table_width: Rc<Cell<Pixels>>,
    pub(super) selected: Option<String>,
    /// Times the waiting draft was pointed out, and that count when its
    /// editor last opened.
    pub(super) reminders: u32,
    pub(super) reminders_seen: u32,
    /// Set while the open draft is edited in the details, not in the editor.
    pub(in crate::ui) inline: Option<InlineFields>,
    pub(super) proto: TransportProtocol,
    pub(super) target_filter: Option<String>,
    pub(super) tag_filter: Option<String>,
    pub(super) popover: Option<RulePopover>,
    pub(in crate::ui) search: Field,
    _search_sub: Subscription,
}

impl Screen {
    pub(in crate::ui) fn new(window: &mut Window, cx: &mut Context<ProxyFilterApp>) -> Self {
        let search = Field::new("", crate::i18n::desk::search_rules, window, cx);
        let entity = search.entity();
        let _search_sub = cx.subscribe(&entity, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            editor: None,
            alternate: ScrollHandle::new(),
            preview: false,
            scroll: UniformListScrollHandle::new(),
            table_width: Rc::new(Cell::new(px(0.))),
            selected: None,
            reminders: 0,
            reminders_seen: 0,
            inline: None,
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
    pub(in crate::ui) fn stash_popover(&mut self) -> StashedPopover {
        StashedPopover(self.popover.take())
    }

    /// Put back what a visit set aside. A batch popover is not: leaving the
    /// page dropped the ticked rows it would have changed.
    pub(in crate::ui) fn restore_popover(&mut self, stashed: StashedPopover, revision: u64) {
        self.popover = stashed.0.and_then(|popover| match popover {
            RulePopover::Action(mut state) => {
                state.rebase(revision).then_some(RulePopover::Action(state))
            }
            _ => None,
        });
    }

    pub(in crate::ui) fn clear_pickers(&mut self) {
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
    }
}
