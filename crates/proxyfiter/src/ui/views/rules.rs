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
pub(in crate::ui) use screen::Screen;
pub(in crate::ui) use style::RuleStyle;

use crate::i18n::rules as tr;
use crate::ui::{
    components::{card, hint, section_header},
    fields, palette, NavTab, ProxyFiterApp, RuleFilter,
};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    tag::Tag,
    theme::ActiveTheme,
    v_flex, Icon, IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::{evaluation_order, RuleAction, TransportProtocol};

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
    let (total_rules, default_action, all) = {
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
            cfg.default_action.clone(),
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
    let page_size = filter::page_size(app.rule_screen.style);
    let index = app.rule_page.min(total.saturating_sub(1) / page_size);
    let page_rows: Vec<rows::RuleRow> = all
        .iter()
        .skip(index * page_size)
        .take(page_size)
        .cloned()
        .collect();
    let mut view = v_flex().gap_3().child(bar::render(app, cx));
    if total_rules == 0 {
        if app.rule_screen.preview {
            view = view.child(preview::render(app, cx));
        }
        view = view.child(empty_hero(app, &default_action, cx));
        return view.when(app.rule.is_none(), |view| {
            view.children(
                pickers::conn_view::panel(app, false, cx).map(|panel| card(cx).child(panel)),
            )
        });
    }
    view = view.child(toolbar::render(app, &all, index, cx));
    if app.rule_screen.preview {
        view = view.child(preview::render(app, cx));
    }
    if page_rows.is_empty() {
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
    } else {
        view = view.child(list::render(app, &page_rows, cx));
    }
    view = view.child(detail::render(app, &all, cx));
    view.when(app.rule.is_none(), |view| {
        view.children(pickers::conn_view::panel(app, false, cx).map(|panel| card(cx).child(panel)))
    })
}

fn empty_hero(
    app: &ProxyFiterApp,
    default_action: &RuleAction,
    cx: &Context<ProxyFiterApp>,
) -> Div {
    let theme = cx.theme();
    let fallback = crate::ui::shell::action_label(default_action);
    card(cx)
        .py_6()
        .px_5()
        .items_center()
        .gap_3()
        .child(
            h_flex()
                .size_11()
                .rounded_full()
                .bg(palette::status_tint(theme.primary, theme.is_dark()))
                .items_center()
                .justify_center()
                .child(
                    Icon::new(AssetIcon::Split)
                        .with_size(px(20.))
                        .text_color(theme.primary),
                ),
        )
        .child(
            v_flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .text_base()
                        .font_semibold()
                        .text_color(theme.foreground)
                        .child(tr::empty_hero_title()),
                )
                .child(
                    div()
                        .max_w(px(540.))
                        .child(hint(tr::empty_hero_subtitle(), cx)),
                ),
        )
        .child(
            Tag::secondary()
                .small()
                .child(tr::empty_hero_fallback(fallback)),
        )
        .child(
            h_flex()
                .flex_wrap()
                .justify_center()
                .items_center()
                .gap_2()
                .pt_1()
                .child(
                    Button::new("empty-new-rule")
                        .small()
                        .primary()
                        .icon(IconName::Plus)
                        .label(tr::empty_hero_new())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.begin_rule(None, String::new(), RuleAction::Direct, window, cx)
                        })),
                )
                .child(processes::read_button_for(
                    app,
                    proc_modal::ProcModalTarget::QuickCreate,
                    cx,
                ))
                .child(
                    Button::new("empty-open-profiles")
                        .small()
                        .outline()
                        .icon(AssetIcon::SlidersHorizontal)
                        .label(tr::empty_hero_import())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_profile_modal(window, cx);
                            cx.notify();
                        })),
                )
                .child(toolbar::template::menu(app, cx)),
        )
}
