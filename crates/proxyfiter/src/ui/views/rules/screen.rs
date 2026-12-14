//! Rule-list screen state: selection, expansion, pickers and the per-style
//! paging inputs. Fields are `pub(super)` so every `rules::*` sibling keeps
//! the access it had when the struct lived in `rules.rs`.
use super::{model, picker, pickers, style::RuleStyle};
use crate::i18n::rules as tr;
use crate::ui::{fields::Field, ProxyFiterApp};
use gpui_kit::component::input::InputEvent;
use gpui_kit::*;
use proxyfiter_core::TransportProtocol;

/// The visible surface can change without dropping any draft or field entities.
pub(in crate::ui) struct Screen {
    expanded: Option<String>,
    pub(super) editor: Option<model::Page>,
    pub(super) alternate: ScrollHandle,
    pub(super) picker: picker::Picker,
    pub(super) proc_search: Field,
    pub(super) connections: pickers::connections::ConnPicker,
    pub(super) preview: bool,
    pub(in crate::ui) style: RuleStyle,
    pub(super) selected: Option<String>,
    pub(super) proto: TransportProtocol,
    pub(super) search: Field,
    // Held only for its Drop side effect: it keeps the search subscription alive.
    #[allow(dead_code)]
    search_sub: Subscription,
    // Same for the process-picker search box; typing also resets its page.
    #[allow(dead_code)]
    proc_sub: Subscription,
}

impl Screen {
    pub(in crate::ui) fn new(window: &mut Window, cx: &mut Context<ProxyFiterApp>) -> Self {
        let search = Field::new("", tr::search_all, window, cx);
        let entity = search.entity();
        let search_sub = cx.subscribe(&entity, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let proc_search = Field::new("", tr::search_process, window, cx);
        let proc_entity = proc_search.entity();
        let proc_sub = cx.subscribe(&proc_entity, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.rule_screen.picker.page = 0;
                cx.notify();
            }
        });
        Self {
            expanded: None,
            editor: None,
            alternate: ScrollHandle::new(),
            picker: picker::Picker::default(),
            proc_search,
            connections: pickers::connections::ConnPicker::new(window, cx),
            proc_sub,
            preview: false,
            style: RuleStyle::default(),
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
        self.picker.dismiss();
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
    pub(in crate::ui) fn reset_after_profile_switch(&mut self) {
        self.selected = None;
        self.expanded = None;
        self.preview = false;
        self.picker.dismiss();
        self.connections.dismiss();
    }
}
