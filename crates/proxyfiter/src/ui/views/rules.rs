//! Saved policy, local drafts and offline previews have distinct lifetimes.
mod actions;
mod decision;
mod editor;
mod list;
mod model;
mod picker;
mod preview;
mod processes;

pub(in crate::ui) use preview::TestFlow;

use crate::i18n::rules as tr;
use crate::ui::{
    components::{card, hint, section_header},
    controls::pager,
    fields::choice,
    NavTab, ProxyFiterApp, RuleFilter,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, v_flex, IconName, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::RuleAction;

/// The visible surface can change without dropping any draft or field entities.
#[derive(Default)]
pub(in crate::ui) struct Screen {
    expanded: Option<String>,
    editor: Option<model::Page>,
    alternate: ScrollHandle,
    picker: picker::Picker,
    preview: bool,
}

impl Screen {
    pub(in crate::ui) fn clear_processes(&mut self) {
        self.picker.dismiss();
    }

    pub(in crate::ui) fn forget(&mut self, id: &str) {
        if self.expanded.as_deref() == Some(id) {
            self.expanded = None;
        }
    }
}

impl ProxyFiterApp {
    pub(in crate::ui) fn open_rule_editor(&mut self) {
        self.rule_screen.clear_processes();
        self.rule_screen.alternate = ScrollHandle::new();
        self.show_rule_editor(true);
    }

    fn show_rule_editor(&mut self, edit: bool) {
        if self.rule.is_some() && edit != self.rule_screen.editor.is_some() {
            self.page_scrolls
                .swap_viewport(NavTab::Rules, &mut self.rule_screen.alternate);
            // A read-only page of up to twelve saved rules is enough while typing.
            self.rule_screen.editor = edit.then(|| {
                model::Page::new(&self.core.config.read(), self.rule_filter, self.rule_page)
            });
            self.confirm = None;
            self.interfaces = None;
        }
    }

    /// Only successful publication or a separately confirmed discard closes the draft.
    pub(in crate::ui) fn close_rule_editor(&mut self) {
        self.show_rule_editor(false);
        self.rule = None;
    }
}

pub(crate) fn render(app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> Div {
    if let (Some(draft), Some(page)) = (&app.rule, &app.rule_screen.editor) {
        let form = editor::render(app, draft, page, cx);
        return if app.compact {
            form
        } else {
            h_flex()
                .gap_3()
                .items_start()
                .child(list::context(app, page, cx).w(px(308.)).flex_shrink_0())
                .child(form.min_w_0().flex_1())
        };
    }
    let page = model::Page::new(&app.core.config.read(), app.rule_filter, app.rule_page);
    let hits = app.core.rule_engine.hit_snapshot();
    let mut view = v_flex().gap_3().child(toolbar(app, &page, cx));
    if app.rule_screen.preview {
        view = view.child(preview::render(app, cx));
    }
    if page.rules.is_empty() {
        view = view.child(card(cx).child(section_header(
            tr::no_rules_title(),
            tr::no_rules_hint(),
            None,
            cx,
        )));
    } else {
        view = view.child(list::rows(app, page.rules, hits, cx));
    }
    view.when(app.rule.is_none(), |view| {
        view.child(processes::render(app, cx))
    })
}

pub(super) type FilterLabel = fn() -> &'static str;

pub(super) const FILTERS: [(RuleFilter, FilterLabel); 5] = [
    (RuleFilter::All, tr::all),
    (RuleFilter::Direct, tr::direct),
    (RuleFilter::Proxy, tr::proxy),
    (RuleFilter::DirectNic, tr::direct_nic),
    (RuleFilter::Block, tr::block),
];

fn toolbar(app: &ProxyFiterApp, page: &model::Page, cx: &Context<ProxyFiterApp>) -> Div {
    let draft = app.rule.is_some();
    let add = if draft {
        Button::new("resume-rule")
            .small()
            .primary()
            .label(tr::resume())
            .on_click(cx.listener(|this, _, _, cx| {
                this.show_rule_editor(true);
                cx.notify();
            }))
    } else {
        Button::new("new-rule")
            .small()
            .primary()
            .icon(IconName::Plus)
            .label(tr::new_rule())
            .on_click(cx.listener(|this, _, w, cx| {
                this.begin_rule(None, String::new(), RuleAction::Block, w, cx)
            }))
    };
    let preview = Button::new("toggle-rule-preview")
        .small()
        .outline()
        .label(if app.rule_screen.preview {
            tr::hide_preview()
        } else {
            tr::show_preview()
        })
        .on_click(cx.listener(|this, _, _, cx| {
            this.rule_screen.preview = !this.rule_screen.preview;
            this.confirm = None;
            cx.notify();
        }));
    let actions = h_flex().items_center().gap_2().child(preview).child(add);
    let filters = h_flex()
        .items_center()
        .gap_1()
        .children(FILTERS.into_iter().enumerate().map(|(i, (filter, label))| {
            choice(("filter-rule", i), label(), app.rule_filter == filter).on_click(cx.listener(
                move |this, _, _, cx| {
                    if this.rule_filter != filter {
                        this.rule_filter = filter;
                        this.rule_page = 0;
                    }
                    this.confirm = None;
                    cx.notify();
                },
            ))
        }));
    card(cx)
        .gap_2()
        .child(section_header(
            tr::saved_rules(),
            if draft {
                tr::draft_hint()
            } else {
                tr::priority_hint()
            },
            Some(actions.into_any_element()),
            cx,
        ))
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .flex_wrap()
                .child(hint(tr::unmatched(model::action(&page.default)), cx))
                .when(!draft, |row| row.child(default_button(cx))),
        )
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .flex_wrap()
                .justify_between()
                .child(filters)
                .child(pager(
                    "rules",
                    page.count,
                    page.index,
                    |app, index| {
                        app.rule_page = index;
                        app.confirm = None;
                    },
                    cx,
                )),
        )
}

fn default_button(cx: &Context<ProxyFiterApp>) -> Button {
    Button::new("default-action")
        .small()
        .ghost()
        .label(tr::edit_default())
        .on_click(cx.listener(|this, _, window, cx| {
            if this.rule.is_some() {
                return;
            }
            let action = this.core.config.read().default_action.clone();
            this.begin_rule(None, String::new(), action, window, cx);
            if let Some(draft) = &mut this.rule {
                draft.is_default = true;
            }
        }))
}
