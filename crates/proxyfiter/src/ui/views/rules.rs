//! Saved policy, local drafts and offline previews have distinct lifetimes.
mod actions;
mod bar;
mod decision;
mod detail;
mod editor;
mod filter;
mod list;
mod model;
mod nav_state;
mod picker;
mod pickers;
mod preview;
mod proc_editor;
mod processes;
mod rows;
mod screen;
mod style;
mod templates;
mod toolbar;

pub(in crate::ui) use preview::TestFlow;
pub(in crate::ui) use rows::{classify_host, ActionKind, HostItem, HostKind};
pub(in crate::ui) use screen::Screen;
pub(in crate::ui) use style::RuleStyle;

use crate::i18n::rules as tr;
use crate::ui::{
    components::{card, section_header},
    fields, NavTab, ProxyFiterApp, RuleFilter,
};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::evaluation_order;

pub(super) type FilterLabel = fn() -> &'static str;

pub(super) const FILTERS: [(RuleFilter, FilterLabel); 6] = [
    (RuleFilter::All, tr::all),
    (RuleFilter::Direct, tr::direct),
    (RuleFilter::Proxy, tr::proxy),
    (RuleFilter::DirectNic, tr::direct_nic),
    (RuleFilter::Block, tr::block),
    (RuleFilter::Disabled, tr::disabled),
];

impl ProxyFiterApp {
    pub(in crate::ui) fn open_rule_editor(&mut self) {
        self.rule_screen.clear_pickers();
        self.rule_screen.alternate = ScrollHandle::new();
        self.show_rule_editor(true);
    }

    fn show_rule_editor(&mut self, edit: bool) {
        if self.rule.is_some() && edit != self.rule_screen.editor.is_some() {
            self.page_scrolls
                .swap_viewport(NavTab::Rules, &mut self.rule_screen.alternate);
            // Collapsing or closing the editor clears every picker too.
            if !edit {
                self.rule_screen.clear_pickers();
            }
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

    /// Open the editor for an existing rule, keeping its evaluation position.
    pub(in crate::ui) fn edit_rule(
        &mut self,
        rule: proxyfiter_core::RoutingRule,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_rule(
            Some(rule.clone()),
            String::new(),
            rule.action.clone(),
            window,
            cx,
        );
    }

    /// Duplicate a rule into a fresh draft placed right after the original.
    pub(in crate::ui) fn clone_rule(
        &mut self,
        rule: &proxyfiter_core::RoutingRule,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let clone = rows::clone_spec(rule, fields::fresh_id("rule"));
        let after = rule.id.clone();
        self.begin_rule(Some(clone), String::new(), rule.action.clone(), window, cx);
        if let Some(draft) = &mut self.rule {
            draft.clone_after(after);
        }
    }

    /// After a draft save, select the rule and turn the list to its page.
    pub(in crate::ui) fn reveal_saved_rule(&mut self, id: &str) {
        self.rule_screen.selected = Some(id.to_owned());
        let position = {
            let cfg = self.core.config.read();
            evaluation_order(&cfg.rules)
                .iter()
                .position(|&i| cfg.rules[i].id == id)
        };
        if let Some(position) = position {
            self.rule_page = position / filter::page_size(self.rule_screen.style);
        }
    }

    /// Move a rule inside the evaluation order, then normalize priorities.
    pub(in crate::ui) fn reorder_rule(
        &mut self,
        id: &str,
        how: proxyfiter_core::Move,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rule_id = id.to_owned();
        let target_id = rule_id.clone();
        self.try_config(
            tr::reorder_message(),
            window,
            cx,
            move |cfg| proxyfiter_core::move_rule(&mut cfg.rules, &rule_id, how).map(|_| ()),
            move |app, ok, _, _| {
                if ok {
                    // Reorder only runs on the unfiltered order, so the moved rule's
                    // evaluation index maps directly onto the visible page.
                    let cfg = app.core.config.read();
                    let order = evaluation_order(&cfg.rules);
                    if let Some(position) = order.iter().position(|&i| cfg.rules[i].id == target_id)
                    {
                        app.rule_page = filter::page_for_position(
                            position,
                            filter::page_size(app.rule_screen.style),
                        );
                    }
                }
            },
        );
        cx.notify();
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
    let all = {
        let cfg = app.core.config.read();
        let hits = app.core.rule_engine.hit_snapshot();
        let search = app.rule_screen.search.text(cx);
        let nics = app
            .interfaces
            .as_deref()
            .map(rows::nic_names)
            .unwrap_or_default();
        filter::visible_rows(
            &cfg.rules,
            &cfg.proxies,
            app.rule_filter,
            app.rule_screen.proto,
            &search,
            &hits,
            &nics,
        )
    };
    let total = all.len();
    let page_size = filter::page_size(app.rule_screen.style);
    let index = app.rule_page.min(total.saturating_sub(1) / page_size);
    let page_rows: Vec<rows::RuleRow> = all
        .iter()
        .skip(index * page_size)
        .take(page_size)
        .cloned()
        .collect();
    let mut view = v_flex()
        .gap_3()
        .child(bar::render(app, cx))
        .child(toolbar::render(app, &all, index, cx));
    if app.rule_screen.preview {
        view = view.child(preview::render(app, cx));
    }
    if page_rows.is_empty() {
        view = view.child(card(cx).child(section_header(
            tr::no_matches_title(),
            tr::no_matches_hint(),
            None,
            cx,
        )));
    } else {
        view = view.child(list::render(app, &page_rows, cx));
    }
    view = view.child(detail::render(app, &all, cx));
    view.when(app.rule.is_none(), |view| {
        view.child(processes::render(app, cx))
            .children(pickers::conn_view::panel(app, false, cx).map(|panel| card(cx).child(panel)))
    })
}
