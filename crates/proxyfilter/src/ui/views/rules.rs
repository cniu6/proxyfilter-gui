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
pub(in crate::ui) mod proc_modal;
mod processes;
mod rows;
mod screen;
mod style;
mod templates;
mod toolbar;

pub(in crate::ui) use preview::TestFlow;
pub(in crate::ui) use rows::{classify_host, ActionKind, HostItem, HostKind};
pub use screen::PageSizeChoice;
pub(in crate::ui) use screen::Screen;
pub(in crate::ui) use style::RuleStyle;

use crate::i18n::{common, nodes as nodes_tr, rules as tr};
use crate::ui::{
    components::{card, hint, section_header},
    fields, tokens,
    widgets::segmented::segmented,
    NavTab, ProxyFilterApp, RuleFilter,
};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::Button, h_flex, theme::ActiveTheme, v_flex, Disableable, IconName, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{evaluation_order, TransportProtocol};

pub(super) type FilterLabel = fn() -> &'static str;

pub(super) const FILTERS: [(RuleFilter, FilterLabel); 6] = [
    (RuleFilter::All, tr::all),
    (RuleFilter::Direct, tr::direct),
    (RuleFilter::Proxy, tr::proxy),
    (RuleFilter::DirectNic, tr::direct_nic),
    (RuleFilter::Block, tr::block),
    (RuleFilter::Disabled, tr::disabled),
];

impl ProxyFilterApp {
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
        rule: proxyfilter_core::RoutingRule,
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
        rule: &proxyfilter_core::RoutingRule,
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
            self.rule_page =
                filter::page_for_position(position, self.rule_screen.effective_page_size());
        }
    }

    /// Move a rule inside the evaluation order, then normalize priorities.
    pub(in crate::ui) fn reorder_rule(
        &mut self,
        id: &str,
        how: proxyfilter_core::Move,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rule_id = id.to_owned();
        let target_id = rule_id.clone();
        self.try_config(
            tr::reorder_message(),
            window,
            cx,
            move |cfg| proxyfilter_core::move_rule(&mut cfg.rules, &rule_id, how).map(|_| ()),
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
                            app.rule_screen.effective_page_size(),
                        );
                    }
                }
            },
        );
        cx.notify();
    }

    /// Drag-and-drop move a rule directly onto another rule's priority slot.
    pub(in crate::ui) fn reorder_rule_to(
        &mut self,
        from_id: &str,
        to_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if from_id == to_id || from_id.is_empty() || to_id.is_empty() {
            return;
        }
        let source_id = from_id.to_owned();
        let target_id = to_id.to_owned();
        let reveal_id = source_id.clone();
        self.try_config(
            tr::reorder_message(),
            window,
            cx,
            move |cfg| {
                proxyfilter_core::move_rule_to(&mut cfg.rules, &source_id, &target_id).map(|_| ())
            },
            move |app, ok, _, _| {
                if ok {
                    app.rule_screen.selected = Some(reveal_id.clone());
                    let cfg = app.core.config.read();
                    let order = evaluation_order(&cfg.rules);
                    if let Some(position) = order.iter().position(|&i| cfg.rules[i].id == reveal_id)
                    {
                        app.rule_page = filter::page_for_position(
                            position,
                            app.rule_screen.effective_page_size(),
                        );
                    }
                }
            },
        );
        cx.notify();
    }

    /// Move a dragged rule directly to a 0-based evaluation index (used for cross-page drop).
    pub(in crate::ui) fn reorder_rule_to_index(
        &mut self,
        from_id: &str,
        target_pos: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if from_id.is_empty() {
            return;
        }
        let source_id = from_id.to_owned();
        let reveal_id = source_id.clone();
        self.try_config(
            tr::reorder_message(),
            window,
            cx,
            move |cfg| {
                proxyfilter_core::move_rule_to_index(&mut cfg.rules, &source_id, target_pos)
                    .map(|_| ())
            },
            move |app, ok, _, _| {
                if ok {
                    app.rule_screen.selected = Some(reveal_id.clone());
                    let cfg = app.core.config.read();
                    let order = evaluation_order(&cfg.rules);
                    if let Some(position) = order.iter().position(|&i| cfg.rules[i].id == reveal_id)
                    {
                        app.rule_page = filter::page_for_position(
                            position,
                            app.rule_screen.effective_page_size(),
                        );
                    }
                }
            },
        );
        cx.notify();
    }
}

pub(crate) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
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
    let (total_rules, all) = {
        let cfg = app.core.config.read();
        let hits = app.core.rule_engine.hit_snapshot();
        let search = app.rule_screen.search.text(cx);
        let nics = app
            .interfaces
            .as_deref()
            .map(rows::nic_names)
            .unwrap_or_default();
        (
            cfg.rules.len(),
            filter::visible_rows_with_groups(
                &cfg.rules,
                &cfg.proxies,
                &cfg.proxy_groups,
                app.rule_filter,
                app.rule_screen.proto,
                &search,
                &hits,
                &nics,
            ),
        )
    };
    let total = all.len();
    let page_size = app.rule_screen.effective_page_size();
    let pages = if page_size == usize::MAX {
        1
    } else {
        total.div_ceil(page_size.max(1)).max(1)
    };
    let index = app.rule_page.min(pages - 1);
    let page_rows: Vec<rows::RuleRow> = if page_size == usize::MAX {
        all.clone()
    } else {
        all.iter()
            .skip(index * page_size)
            .take(page_size)
            .cloned()
            .collect()
    };
    let mut view = v_flex()
        .gap_2p5()
        .child(bar::render(app, cx))
        .child(toolbar::render(app, &all, cx));
    if app.rule_screen.preview {
        view = view.child(preview::render(app, cx));
    }
    if total_rules > 0 && page_rows.is_empty() {
        let reset = Button::new("reset-rule-filters")
            .small()
            .outline()
            .icon(AssetIcon::RefreshCw)
            .label(tr::empty_hero_clear_filter())
            .on_click(cx.listener(|this, _, window, cx| {
                this.rule_filter = RuleFilter::All;
                this.rule_screen.proto = TransportProtocol::Any;
                this.rule_screen.search.set_text("", window, cx);
                this.rule_page = 0;
                cx.notify();
            }))
            .into_any_element();
        view = view.child(card(cx).child(section_header(
            tr::no_matches_title(),
            tr::no_matches_hint(),
            Some(reset),
            cx,
        )));
    }
    view = view.child(list::render(app, &page_rows, cx));
    view = view.child(pagination_bar(
        app,
        total,
        total_rules,
        index,
        pages,
        page_size,
        cx,
    ));
    view = view.child(detail::render(app, &all, cx));
    view.when(app.rule.is_none(), |view| {
        view.children(pickers::conn_view::panel(app, false, cx).map(|panel| card(cx).child(panel)))
    })
}

#[allow(clippy::too_many_arguments)]
fn pagination_bar(
    app: &ProxyFilterApp,
    total: usize,
    total_rules: usize,
    index: usize,
    pages: usize,
    page_size: usize,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let theme = cx.theme();
    let search = app.rule_screen.search.text(cx);
    let can_drag = filter::reorder_enabled(app.rule_filter, app.rule_screen.proto, &search)
        && app.rule.is_none();
    let first = if total == 0 {
        0
    } else if page_size == usize::MAX {
        1
    } else {
        index * page_size + 1
    };
    let last = if page_size == usize::MAX {
        total
    } else {
        (index * page_size + page_size).min(total)
    };

    let size_options = [
        (PageSizeChoice::Auto, tr::page_size_default()),
        (PageSizeChoice::Size25, "25"),
        (PageSizeChoice::Size50, "50"),
        (PageSizeChoice::All, tr::page_size_all()),
    ];
    let size_switcher = segmented(
        "rules-page-size",
        &size_options,
        app.rule_screen.page_size,
        |this, next, _, _| {
            this.rule_screen.page_size = next;
            this.rule_page = 0;
            this.save_ui_prefs();
        },
        cx,
    );

    let has_prev = index > 0;
    let has_next = index + 1 < pages;

    let mut prev_wrap = div().rounded(tokens::ROW_RADIUS).child(
        Button::new("rules-page-prev")
            .small()
            .outline()
            .icon(IconName::ChevronLeft)
            .label(common::previous())
            .disabled(!has_prev)
            .on_click(cx.listener(move |this, _, _, cx| {
                if index > 0 {
                    this.rule_page = index - 1;
                    this.confirm = None;
                    this.rule_screen.selected = None;
                    cx.notify();
                }
            })),
    );
    if has_prev && can_drag && page_size != usize::MAX {
        let drop_pos = index.saturating_mul(page_size).saturating_sub(1);
        prev_wrap = prev_wrap
            .drag_over::<list::DragRule>(|style, _, _, cx| {
                style
                    .bg(cx.theme().primary.opacity(0.16))
                    .border_1()
                    .border_color(cx.theme().primary)
            })
            .on_drop::<list::DragRule>(cx.listener(
                move |this, dragged: &list::DragRule, window, cx| {
                    this.reorder_rule_to_index(&dragged.id, drop_pos, window, cx);
                },
            ));
    }

    let mut next_wrap = div().rounded(tokens::ROW_RADIUS).child(
        Button::new("rules-page-next")
            .small()
            .outline()
            .icon(IconName::ChevronRight)
            .label(common::next())
            .disabled(!has_next)
            .on_click(cx.listener(move |this, _, _, cx| {
                if index + 1 < pages {
                    this.rule_page = index + 1;
                    this.confirm = None;
                    this.rule_screen.selected = None;
                    cx.notify();
                }
            })),
    );
    if has_next && can_drag && page_size != usize::MAX {
        let drop_pos = (index + 1).saturating_mul(page_size);
        next_wrap = next_wrap
            .drag_over::<list::DragRule>(|style, _, _, cx| {
                style
                    .bg(cx.theme().primary.opacity(0.16))
                    .border_1()
                    .border_color(cx.theme().primary)
            })
            .on_drop::<list::DragRule>(cx.listener(
                move |this, dragged: &list::DragRule, window, cx| {
                    this.reorder_rule_to_index(&dragged.id, drop_pos, window, cx);
                },
            ));
    }

    let left_meta = h_flex()
        .items_center()
        .gap_2p5()
        .flex_wrap()
        .child(hint(tr::rule_count_range(first, last), cx))
        .child(hint(
            if total_rules == 0 {
                tr::list::default_rule_hint()
            } else {
                tr::drag_order_hint()
            },
            cx,
        ));

    let page_badge = div()
        .px_2p5()
        .py_1()
        .rounded(tokens::ROW_RADIUS)
        .bg(theme.muted.opacity(0.45))
        .border_1()
        .border_color(theme.border)
        .text_xs()
        .text_color(theme.foreground)
        .child(nodes_tr::page_summary(total, index + 1, pages));

    card(cx).py_1p5().px_3().child(
        h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap_2()
            .child(left_meta)
            .child(
                h_flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(size_switcher)
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .child(prev_wrap)
                            .child(page_badge)
                            .child(next_wrap),
                    ),
            ),
    )
}
