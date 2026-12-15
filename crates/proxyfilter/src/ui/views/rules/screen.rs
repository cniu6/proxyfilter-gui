//! Rule-list screen state: selection, expansion, pickers and the per-style
//! paging inputs. Fields are `pub(super)` so every `rules::*` sibling keeps
//! the access it had when the struct lived in `rules.rs`.
use super::{filter, model, pickers, style::RuleStyle};
use crate::i18n::rules as tr;
use crate::ui::{fields::Field, ProxyFilterApp};
use gpui_kit::component::input::InputEvent;
use gpui_kit::*;
use proxyfilter_core::TransportProtocol;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PageSizeChoice {
    #[default]
    Auto,
    Size25,
    Size50,
    All,
}

impl PageSizeChoice {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Size25 => "25",
            Self::Size50 => "50",
            Self::All => "all",
        }
    }

    pub(crate) fn parse(value: &str) -> Self {
        match value {
            "25" => Self::Size25,
            "50" => Self::Size50,
            "all" => Self::All,
            _ => Self::Auto,
        }
    }

    pub(super) fn resolve(self, style: RuleStyle) -> usize {
        match self {
            Self::Auto => filter::page_size(style),
            Self::Size25 => 25,
            Self::Size50 => 50,
            Self::All => usize::MAX,
        }
    }
}

/// The visible surface can change without dropping any draft or field entities.
pub(in crate::ui) struct Screen {
    expanded: Option<String>,
    pub(super) editor: Option<model::Page>,
    pub(super) alternate: ScrollHandle,
    pub(super) connections: pickers::connections::ConnPicker,
    pub(super) preview: bool,
    pub(in crate::ui) style: RuleStyle,
    pub(in crate::ui) page_size: PageSizeChoice,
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
            style: RuleStyle::default(),
            page_size: PageSizeChoice::Auto,
            selected: None,
            proto: TransportProtocol::Any,
            search,
            search_sub,
        }
    }

    /// Effective rows per page for the current list style and user page-size choice.
    pub(super) fn effective_page_size(&self) -> usize {
        self.page_size.resolve(self.style)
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
    pub(in crate::ui) fn reset_after_profile_switch(&mut self) {
        self.selected = None;
        self.expanded = None;
        self.preview = false;
        self.connections.dismiss();
    }
}
