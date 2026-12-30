//! Reusable Baidu-style live autocomplete dropdown for single-line text fields
//! (host/IP and port inputs). Supports keyboard navigation, IME safety, click
//! preservation inside the floating popup, match highlighting, and grouping.
mod items;
mod net;
#[cfg(test)]
mod tests;

pub(crate) use items::{
    host_suggestions, port_suggestions, SavedNodeHint, Suggestion, SuggestionGroup,
};
pub(crate) use net::{
    dns_port_suggestions, dns_suggestions, fakeip_pool_suggestions, listen_suggestions, DnsKind,
    LocalNicAddr,
};

use crate::i18n::common;
use crate::ui::components::hint;
use crate::ui::fields::Field;
use crate::ui::palette;
use crate::ui::tokens::{BADGE_TEXT, BODY, CAPTION, CARD_RADIUS, MENU_ITEM_H};
use crate::ui::widgets::control;
use crate::ui::widgets::pill::{tag_pill, TagTone};
use gpui_kit::base::{
    layer_priority, Align, DeferredPopover, ElementExt, GlobalState, Placement, Positioner,
    POPUP_PRIORITY,
};
use gpui_kit::component::input::{Enter, Escape, InputEvent, InputState, MoveDown, MoveUp};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::theme::ActiveTheme;
use gpui_kit::component::{h_flex, v_flex, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::cell::Cell;
use std::rc::Rc;

type BuildFn = Rc<dyn Fn(&str, bool) -> Vec<Suggestion>>;
type PickFn = Rc<dyn Fn(&Suggestion, &mut Window, &mut App)>;

struct SuggestMenu {
    open: bool,
    user_typed: bool,
    selected: Option<usize>,
    suppress_next_change: bool,
    field_bounds: Rc<Cell<Bounds<Pixels>>>,
    popup_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    scroll: ScrollHandle,
    _deferred: Option<DeferredPopover>,
    _sub: Subscription,
}

impl SuggestMenu {
    fn new(input: &Entity<InputState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let sub = cx.subscribe_in(
            input,
            window,
            |menu, input, event: &InputEvent, window, cx| match event {
                InputEvent::Focus => {
                    menu.open = true;
                    menu.user_typed = false;
                    menu.selected = None;
                    window.refresh();
                }
                InputEvent::Blur => {
                    menu.close();
                    window.refresh();
                }
                InputEvent::Change => {
                    if menu.suppress_next_change {
                        menu.suppress_next_change = false;
                        return;
                    }
                    if input.read(cx).focus_handle(cx).is_focused(window) {
                        menu.open = true;
                        menu.user_typed = true;
                        menu.selected = None;
                        window.refresh();
                    }
                }
                InputEvent::PressEnter { .. } => {
                    menu.close();
                    window.refresh();
                }
            },
        );
        Self {
            open: false,
            user_typed: false,
            selected: None,
            suppress_next_change: false,
            field_bounds: Rc::new(Cell::new(Bounds::default())),
            popup_bounds: Rc::new(Cell::new(None)),
            scroll: ScrollHandle::new(),
            _deferred: None,
            _sub: sub,
        }
    }

    fn close(&mut self) {
        self.open = false;
        self.selected = None;
        self.popup_bounds.set(None);
        self._deferred = None;
    }

    fn sync_deferred(&mut self, visible: bool, cx: &mut App) {
        if visible && self._deferred.is_none() {
            self._deferred = Some(GlobalState::register_deferred_popover(cx));
        } else if !visible {
            self._deferred = None;
            self.popup_bounds.set(None);
        }
    }
}

fn has_marked_text(input: &Entity<InputState>, window: &mut Window, cx: &mut App) -> bool {
    input.update(cx, |s, cx| s.marked_text_range(window, cx).is_some())
}

fn accept(
    menu: &Entity<SuggestMenu>,
    input: &Entity<InputState>,
    item: Suggestion,
    on_pick: Option<&PickFn>,
    window: &mut Window,
    cx: &mut App,
) {
    let value = item.value.clone();
    menu.update(cx, |m, cx| {
        m.suppress_next_change = true;
        m.close();
        cx.spawn(async move |menu, cx| {
            let _ = menu.update(cx, |m, _| m.suppress_next_change = false);
        })
        .detach();
    });
    input.update(cx, |s, cx| s.replace_all(value, window, cx));
    if let Some(cb) = on_pick {
        cb(&item, window, cx);
    }
    window.refresh();
}

/// Maps each suggestion index to its child index inside the scrollable list,
/// accounting for optional section headers rendered between groups.
fn item_child_indices(items: &[Suggestion], show_headers: bool) -> Vec<usize> {
    let mut indices = Vec::with_capacity(items.len());
    let mut child = 0usize;
    let mut last_group: Option<SuggestionGroup> = None;
    for item in items {
        if show_headers
            && matches!(
                item.group,
                SuggestionGroup::ExistingNode | SuggestionGroup::Common
            )
            && last_group != Some(item.group)
        {
            child += 1;
        }
        indices.push(child);
        child += 1;
        last_group = Some(item.group);
    }
    indices
}

fn has_both_groups(items: &[Suggestion]) -> bool {
    let has_existing = items
        .iter()
        .any(|s| s.group == SuggestionGroup::ExistingNode);
    let has_common = items.iter().any(|s| s.group == SuggestionGroup::Common);
    has_existing && has_common
}

/// Text input with an attached floating autocomplete list.
#[derive(IntoElement)]
pub(crate) struct SuggestInput {
    state: Entity<InputState>,
    label: SharedString,
    existing_heading: &'static str,
    common_heading: &'static str,
    build: BuildFn,
    on_pick: Option<PickFn>,
    min_popup_w: Pixels,
}

impl SuggestInput {
    pub(crate) fn input(
        state: &Entity<InputState>,
        label: impl Into<SharedString>,
        build: impl Fn(&str, bool) -> Vec<Suggestion> + 'static,
    ) -> Self {
        Self {
            state: state.clone(),
            label: label.into(),
            existing_heading: common::suggest_existing_nodes(),
            common_heading: common::suggest_common_hosts(),
            build: Rc::new(build),
            on_pick: None,
            min_popup_w: px(240.),
        }
    }

    pub(crate) fn existing_heading(mut self, heading: &'static str) -> Self {
        self.existing_heading = heading;
        self
    }

    pub(crate) fn common_heading(mut self, heading: &'static str) -> Self {
        self.common_heading = heading;
        self
    }

    pub(crate) fn min_popup_width(mut self, width: Pixels) -> Self {
        self.min_popup_w = width;
        self
    }

    pub(crate) fn on_pick(
        mut self,
        handler: impl Fn(&Suggestion, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_pick = Some(Rc::new(handler));
        self
    }
}

/// Labeled form field wrapping [`SuggestInput`], matching `Field::render`.
pub(crate) fn field(
    field: &Field,
    label: &'static str,
    common_heading: &'static str,
    build: impl Fn(&str, bool) -> Vec<Suggestion> + 'static,
    on_pick: Option<impl Fn(&Suggestion, &mut Window, &mut App) + 'static>,
    min_popup_w: Pixels,
    cx: &App,
) -> Div {
    let mut input = SuggestInput::input(&field.entity(), label, build)
        .common_heading(common_heading)
        .min_popup_width(min_popup_w);
    if let Some(cb) = on_pick {
        input = input.on_pick(cb);
    }
    v_flex()
        .flex_1()
        .min_w_0()
        .gap_1()
        .child(hint(label, cx))
        .child(input)
}

impl RenderOnce for SuggestInput {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.state.entity_id();
        let menu = window.use_keyed_state(("suggest-menu", id), cx, |window, cx| {
            SuggestMenu::new(&self.state, window, cx)
        });
        let focused = self.state.read(cx).focus_handle(cx).is_focused(window);
        let (is_open, user_typed, selected, field_bounds_slot, popup_bounds_slot, scroll) = {
            let m = menu.read(cx);
            (
                m.open,
                m.user_typed,
                m.selected,
                m.field_bounds.clone(),
                m.popup_bounds.clone(),
                m.scroll.clone(),
            )
        };
        let query = self.state.read(cx).value().to_string();
        let items = if focused && is_open {
            (self.build)(&query, user_typed)
        } else {
            Vec::new()
        };
        let field_bounds = field_bounds_slot.get();
        let has_room = field_bounds.size.width > px(0.);
        if focused && is_open && !items.is_empty() && !has_room {
            window.on_next_frame(|w, _| w.refresh());
        }
        let visible = focused && is_open && !items.is_empty() && has_room;
        menu.update(cx, |m, cx| m.sync_deferred(visible, cx));

        let build_down = Rc::clone(&self.build);
        let build_up = Rc::clone(&self.build);
        let build_enter = Rc::clone(&self.build);
        let (menu_click, menu_down, menu_up, menu_enter, menu_esc) = (
            menu.clone(),
            menu.clone(),
            menu.clone(),
            menu.clone(),
            menu.clone(),
        );
        let (in_click, in_down, in_up, in_enter, in_esc) = (
            self.state.clone(),
            self.state.clone(),
            self.state.clone(),
            self.state.clone(),
            self.state.clone(),
        );
        let on_pick_enter = self.on_pick.clone();
        let field_bounds_prepaint = field_bounds_slot.clone();

        let mut root = div()
            .w_full()
            .min_w_0()
            .on_prepaint(move |bounds, _, _| field_bounds_prepaint.set(bounds))
            .capture_any_mouse_down(move |event: &MouseDownEvent, window, cx| {
                if event.button != MouseButton::Left {
                    return;
                }
                let is_focused = in_click.read(cx).focus_handle(cx).is_focused(window);
                if is_focused && !menu_click.read(cx).open {
                    menu_click.update(cx, |m, _| {
                        m.open = true;
                        m.user_typed = false;
                        m.selected = None;
                    });
                    window.refresh();
                }
            })
            .capture_action(move |_: &MoveDown, window, cx| {
                if has_marked_text(&in_down, window, cx) {
                    return;
                }
                let (open, typed, sel) = {
                    let m = menu_down.read(cx);
                    (m.open, m.user_typed, m.selected)
                };
                let query = in_down.read(cx).value().to_string();
                let list = build_down(&query, if open { typed } else { false });
                if list.is_empty() {
                    return;
                }
                let next = match (open, sel) {
                    (false, _) | (true, None) => 0,
                    (true, Some(i)) => (i + 1) % list.len(),
                };
                let child_ix = item_child_indices(&list, has_both_groups(&list))[next];
                menu_down.update(cx, |m, _| {
                    m.open = true;
                    if !open {
                        m.user_typed = false;
                    }
                    m.selected = Some(next);
                    m.scroll.scroll_to_item(child_ix);
                });
                window.refresh();
                cx.stop_propagation();
            })
            .capture_action(move |_: &MoveUp, window, cx| {
                if has_marked_text(&in_up, window, cx) {
                    return;
                }
                let (open, typed, sel) = {
                    let m = menu_up.read(cx);
                    (m.open, m.user_typed, m.selected)
                };
                if !open {
                    return;
                }
                let query = in_up.read(cx).value().to_string();
                let list = build_up(&query, typed);
                if list.is_empty() {
                    return;
                }
                let next = match sel {
                    None => Some(list.len() - 1),
                    Some(0) => None,
                    Some(i) => Some(i - 1),
                };
                menu_up.update(cx, |m, _| {
                    m.selected = next;
                    if let Some(ix) = next {
                        let child_ix = item_child_indices(&list, has_both_groups(&list))[ix];
                        m.scroll.scroll_to_item(child_ix);
                    }
                });
                window.refresh();
                cx.stop_propagation();
            })
            .capture_action(move |action: &Enter, window, cx| {
                if action.secondary || action.shift {
                    return;
                }
                if has_marked_text(&in_enter, window, cx) {
                    return;
                }
                let (open, typed, sel) = {
                    let m = menu_enter.read(cx);
                    (m.open, m.user_typed, m.selected)
                };
                if !open {
                    return;
                }
                let Some(ix) = sel else {
                    menu_enter.update(cx, |m, _| m.close());
                    window.refresh();
                    return;
                };
                let query = in_enter.read(cx).value().to_string();
                let list = build_enter(&query, typed);
                if let Some(item) = list.get(ix).cloned() {
                    accept(
                        &menu_enter,
                        &in_enter,
                        item,
                        on_pick_enter.as_ref(),
                        window,
                        cx,
                    );
                    cx.stop_propagation();
                } else {
                    menu_enter.update(cx, |m, _| m.close());
                    window.refresh();
                }
            })
            .capture_action(move |_: &Escape, window, cx| {
                if has_marked_text(&in_esc, window, cx) {
                    return;
                }
                if !menu_esc.read(cx).open {
                    return;
                }
                menu_esc.update(cx, |m, _| m.close());
                window.refresh();
                cx.stop_propagation();
            })
            .child(
                control::input(&self.state, self.label.clone())
                    .keep_open_in(popup_bounds_slot.clone()),
            );

        if visible {
            let max_w = (window.viewport_size().width - px(24.)).max(px(180.));
            let popup_w = field_bounds.size.width.max(self.min_popup_w).min(max_w);
            let show_headers = has_both_groups(&items);
            let mut list_body = v_flex()
                .id(("suggest-list", id))
                .w_full()
                .max_h(px(256.))
                .overflow_y_scroll()
                .track_scroll(&scroll);
            let mut last_group: Option<SuggestionGroup> = None;
            let theme = cx.theme();
            let primary = theme.primary;
            let muted = theme.muted_foreground;
            let hover_bg = theme.accent;
            let active_bg = palette::checked(cx);
            for (ix, item) in items.iter().enumerate() {
                if show_headers
                    && matches!(
                        item.group,
                        SuggestionGroup::ExistingNode | SuggestionGroup::Common
                    )
                    && last_group != Some(item.group)
                {
                    let heading = match item.group {
                        SuggestionGroup::ExistingNode => self.existing_heading,
                        SuggestionGroup::Common => self.common_heading,
                        SuggestionGroup::QuickFill => "",
                    };
                    list_body = list_body.child(
                        div()
                            .px_2()
                            .pt_1p5()
                            .pb_0p5()
                            .text_size(BADGE_TEXT)
                            .text_color(muted)
                            .child(heading),
                    );
                }
                last_group = Some(item.group);
                let is_selected = selected == Some(ix);
                let shown_text = item.display.as_deref().unwrap_or(item.value.as_str());
                let hl_query = item.highlight_query.as_deref().unwrap_or(query.as_str());
                let (pre, matched, post) = items::split_highlight(shown_text, hl_query);
                let mut value_el = h_flex().min_w_0().flex_shrink_0().text_size(BODY);
                if matched.is_empty() {
                    value_el = value_el.child(post.to_owned());
                } else {
                    if !pre.is_empty() {
                        value_el = value_el.child(pre.to_owned());
                    }
                    value_el = value_el.child(
                        div()
                            .font_semibold()
                            .text_color(primary)
                            .child(matched.to_owned()),
                    );
                    if !post.is_empty() {
                        value_el = value_el.child(post.to_owned());
                    }
                }
                let tone = match item.group {
                    SuggestionGroup::QuickFill | SuggestionGroup::ExistingNode => TagTone::Accent,
                    SuggestionGroup::Common => TagTone::Neutral,
                };
                let a11y = if item.detail.is_empty() {
                    shown_text.to_owned()
                } else {
                    format!("{shown_text} · {}", item.detail)
                };
                let row_menu = menu.clone();
                let row_input = self.state.clone();
                let row_item = item.clone();
                let row_pick = self.on_pick.clone();
                list_body = list_body.child(
                    h_flex()
                        .id(("suggest-row", id.as_u64() * 64 + ix as u64))
                        .w_full()
                        .h(MENU_ITEM_H)
                        .px_2()
                        .gap_2()
                        .items_center()
                        .rounded(px(4.))
                        .cursor_pointer()
                        .aria_label(a11y)
                        .when(is_selected, |row| row.bg(active_bg))
                        .hover(move |s| s.bg(hover_bg))
                        .on_click(move |_, window, cx| {
                            accept(
                                &row_menu,
                                &row_input,
                                row_item.clone(),
                                row_pick.as_ref(),
                                window,
                                cx,
                            );
                        })
                        .child(value_el)
                        .when_some(item.badge.clone(), |row, badge| {
                            row.child(tag_pill(badge, tone, cx))
                        })
                        .when(!item.detail.is_empty(), |row| {
                            row.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(CAPTION)
                                    .text_color(muted)
                                    .text_right()
                                    .truncate()
                                    .child(item.detail.clone()),
                            )
                        }),
                );
            }
            let panel = div()
                .occlude()
                .w(popup_w)
                .p_1()
                .rounded(CARD_RADIUS)
                .bg(theme.popover)
                .border_1()
                .border_color(theme.border)
                .shadow_md()
                .capture_any_mouse_down(|_, window, _| window.prevent_default())
                .child(
                    div()
                        .relative()
                        .w_full()
                        .child(list_body)
                        .vertical_scrollbar(&scroll),
                );
            let pos_bounds = popup_bounds_slot.clone();
            root = root.child(
                deferred(
                    Positioner::side(field_bounds)
                        .placement(Placement::Bottom)
                        .align(Align::Start)
                        .offset(px(4.))
                        .margin(px(8.))
                        .on_position(move |pos| pos_bounds.set(Some(pos.bounds)))
                        .child(panel),
                )
                .with_priority(layer_priority(POPUP_PRIORITY)),
            );
        }
        root
    }
}
