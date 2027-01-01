//! What an open picker shows: an optional heading, search, quick choices, the
//! grouped rows and a footer with the way to the node page. Section titles,
//! names and footer text start on one left edge; the tick sits on the right.
use super::facts::{facts, Facts, Health, Spot};
use super::{RowFit, TargetKind, UpstreamRow};
use crate::i18n::{nodes as n_tr, rules as tr, rules::editor as e_tr};
use crate::ui::components::hint;
use crate::ui::fields::Field;
use crate::ui::rule_draft::UdpFit;
use crate::ui::tokens::{BADGE_TEXT, BODY, CAPTION};
use crate::ui::views::ip_places;
use crate::ui::widgets::control::{search_input, ControlExt};
use crate::ui::widgets::dense_table::icon_action;
use crate::ui::widgets::pill::{tag_pill, TagTone};
use crate::ui::widgets::prose::prose;
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::InputEvent;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::theme::ActiveTheme;
use gpui_kit::component::{h_flex, v_flex, Disableable, Icon, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::HashMap;
use std::rc::Rc;

const HEADING_H: f32 = 24.;
const ROW_H: f32 = 46.;
/// The list shows about this much before it scrolls.
const LIST_MAX_H: f32 = 368.;

/// What a click on a row does; the flag is a double click.
pub(crate) type Pick =
    Rc<dyn Fn(&mut ProxyFilterApp, &UpstreamRow, bool, &mut Window, &mut Context<ProxyFilterApp>)>;
/// What the Enter key does instead of picking the first row found.
pub(crate) type Submit = Rc<dyn Fn(&mut ProxyFilterApp, &mut Window, &mut Context<ProxyFilterApp>)>;

/// Search text and scroll position of one open picker.
pub(crate) struct PanelState {
    pub search: Field,
    list: ListState,
    _sub: Subscription,
}

impl PanelState {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<ProxyFilterApp>) -> Self {
        let search = Field::new("", tr::popover_search_target, window, cx);
        let list = ListState::new(0, ListAlignment::Top, px(200.));
        let reset = list.clone();
        let _sub = cx.subscribe(&search.entity(), move |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                // Found rows differ: start at the top with fresh heights.
                reset.reset(0);
                cx.notify();
            }
        });
        Self { search, list, _sub }
    }

    pub(crate) fn refresh_language(&self, window: &mut Window, cx: &mut App) {
        self.search.refresh(window, cx);
    }
}

/// Everything one picker shows, beside its search box.
pub(crate) struct Panel {
    pub title: Option<SharedString>,
    pub hint: Option<SharedString>,
    pub rows: Vec<UpstreamRow>,
    pub selected: Vec<String>,
    /// Picking adds or removes a row and the picker stays open.
    pub multi: bool,
    /// The choice has to carry UDP, so rows that cannot are off.
    pub udp: bool,
    /// Saving turns a node's UDP switch on, so those nodes stay pickable.
    pub udp_enables: bool,
    /// Nodes whose UDP switch this choice turns on when saved.
    pub enabling: Vec<String>,
    /// Buttons above the rows, such as Direct and Block.
    pub quick: Vec<AnyElement>,
    /// Extra text at the end of a row's first line, by id.
    pub extra: HashMap<String, SharedString>,
    pub notes: Vec<AnyElement>,
    /// Footer text on the left, such as what is picked.
    pub summary: Option<SharedString>,
    /// Footer button on the right, such as Confirm.
    pub action: Option<AnyElement>,
    pub on_pick: Pick,
    pub on_submit: Option<Submit>,
}

impl Panel {
    pub(crate) fn new(rows: Vec<UpstreamRow>, on_pick: Pick) -> Self {
        Self {
            title: None,
            hint: None,
            rows,
            selected: Vec::new(),
            multi: false,
            udp: false,
            udp_enables: false,
            enabling: Vec::new(),
            quick: Vec::new(),
            extra: HashMap::new(),
            notes: Vec::new(),
            summary: None,
            action: None,
            on_pick,
            on_submit: None,
        }
    }
}

/// The picker grows with the window, so long names and places have room.
pub(crate) fn width(app: &ProxyFilterApp) -> Pixels {
    let view = app.desk.view.0;
    px((view * 0.38)
        .clamp(420., 620.)
        .min(view - 24.)
        .floor()
        .max(280.))
}

#[derive(Clone, Copy)]
enum Item {
    Heading(TargetKind),
    Row(usize),
}

impl Item {
    fn height(self) -> f32 {
        match self {
            Self::Heading(_) => HEADING_H,
            Self::Row(_) => ROW_H,
        }
    }
}

/// Rows the search finds, groups first, each kind under its heading.
fn items(rows: &[UpstreamRow], query: &str) -> Vec<Item> {
    let mut items = Vec::new();
    for kind in [TargetKind::Group, TargetKind::Chain, TargetKind::Node] {
        let found: Vec<usize> = (0..rows.len())
            .filter(|&i| rows[i].kind == kind && rows[i].matches(query))
            .collect();
        if !found.is_empty() {
            items.push(Item::Heading(kind));
            items.extend(found.into_iter().map(Item::Row));
        }
    }
    items
}

/// A row that cannot take a choice that has to carry UDP.
fn disabled(udp: bool, enables: bool, row: &UpstreamRow) -> bool {
    let fits = match row.fit {
        RowFit::Node(UdpFit::Disabled) => enables,
        fit => fit.pickable_udp(),
    };
    udp && !fits
}

/// What the rows need while the list draws them.
struct Shared {
    rows: Vec<UpstreamRow>,
    selected: Vec<String>,
    udp: bool,
    udp_enables: bool,
    enabling: Vec<String>,
    extra: HashMap<String, SharedString>,
    on_pick: Pick,
    entity: WeakEntity<ProxyFilterApp>,
}

pub(crate) fn render(
    app: &ProxyFilterApp,
    entity: &WeakEntity<ProxyFilterApp>,
    state: &PanelState,
    panel: Panel,
    cx: &App,
) -> Div {
    let theme = cx.theme().clone();
    let query = state.search.text(cx).trim().to_lowercase();
    let items = Rc::new(items(&panel.rows, &query));
    if state.list.item_count() != items.len() {
        state.list.reset(items.len());
    }
    let max_h = (app.desk.view.1 - 320.).clamp(ROW_H * 2. + HEADING_H, LIST_MAX_H);
    let height = items
        .iter()
        .map(|item| item.height())
        .sum::<f32>()
        .min(max_h);
    // Enter takes the first row the search left, unless the caller says.
    let first = items.iter().find_map(|item| match item {
        Item::Row(i) if !disabled(panel.udp, panel.udp_enables, &panel.rows[*i]) => {
            Some(panel.rows[*i].clone())
        }
        _ => None,
    });

    let shared = Rc::new(Shared {
        rows: panel.rows,
        selected: panel.selected,
        udp: panel.udp,
        udp_enables: panel.udp_enables,
        enabling: panel.enabling,
        extra: panel.extra,
        on_pick: panel.on_pick,
        entity: entity.clone(),
    });
    let body = if items.is_empty() {
        let text = if shared.rows.is_empty() {
            e_tr::no_upstreams()
        } else {
            tr::popover_no_targets()
        };
        div()
            .py_3()
            .px_2()
            .text_center()
            .child(hint(text, cx))
            .into_any_element()
    } else {
        let drawn = shared.clone();
        let layout = items.clone();
        let rows = list(state.list.clone(), move |ix, _, cx| match layout.get(ix) {
            Some(Item::Heading(kind)) => heading(*kind, cx),
            Some(Item::Row(i)) => row(&drawn, *i, cx),
            None => div().into_any_element(),
        })
        .size_full();
        div()
            .relative()
            .w_full()
            .h(px(height))
            .child(rows)
            .vertical_scrollbar(&state.list)
            .into_any_element()
    };

    let enter = entity.clone();
    let done = panel.multi.then(|| {
        let close = entity.clone();
        Button::new("upstream-done")
            .primary()
            .text_label(n_tr::picker_done())
            .on_click(move |_, _, cx| {
                let _ = close.update(cx, |this, cx| {
                    this.upstream_menu = None;
                    cx.notify();
                });
            })
    });
    let on_submit = panel.on_submit;
    let multi = panel.multi;
    let pick_first = shared.clone();
    let mut view =
        v_flex()
            .w_full()
            .gap_2()
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                if event.keystroke.key != "enter" || event.keystroke.modifiers.shift {
                    return;
                }
                let _ = enter.update(cx, |this, cx| {
                    if let Some(submit) = &on_submit {
                        submit(this, window, cx);
                        cx.stop_propagation();
                    } else if let Some(row) = first.as_ref().filter(|_| !multi) {
                        (pick_first.on_pick)(this, row, false, window, cx);
                        cx.stop_propagation();
                    }
                });
            });
    if panel.title.is_some() || panel.hint.is_some() {
        view = view.child(
            v_flex()
                .gap_0p5()
                // Level with the text inside the rows below.
                .px(px(9.))
                .when_some(panel.title, |head, title| {
                    head.child(
                        div()
                            .text_size(BODY)
                            .font_semibold()
                            .truncate()
                            .child(title),
                    )
                })
                .when_some(panel.hint, |head, text| {
                    head.child(
                        div()
                            .text_size(CAPTION)
                            .text_color(theme.muted_foreground)
                            .child(prose(text)),
                    )
                }),
        );
    }
    view = view.child(search_input(
        &state.search.entity(),
        tr::popover_search_target(),
    ));
    if !panel.quick.is_empty() {
        view = view.child(
            h_flex()
                .items_center()
                .gap_1p5()
                .flex_wrap()
                .children(panel.quick),
        );
    }
    view = view
        .child(div().h(px(1.)).w_full().bg(theme.border))
        .child(body)
        .children(panel.notes.into_iter().map(|note| div().px_2().child(note)));

    let manage = entity.clone();
    view.child(
        h_flex()
            .pt_1p5()
            .border_t_1()
            .border_color(theme.border)
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px(px(9.))
                    .truncate()
                    .text_size(CAPTION)
                    .text_color(theme.muted_foreground)
                    .children(panel.summary),
            )
            .child(
                Button::new("upstream-manage")
                    .ghost()
                    .icon(AssetIcon::ArrowUpRight)
                    .text_label(n_tr::picker_manage())
                    .on_click(move |_, window, cx| {
                        let _ = manage.update(cx, |this, cx| {
                            this.visit_upstream(None, window, cx);
                        });
                    }),
            )
            .children(panel.action)
            .children(done),
    )
}

fn heading(kind: TargetKind, cx: &App) -> AnyElement {
    let text = match kind {
        TargetKind::Group => tr::popover_section_groups(),
        TargetKind::Chain => tr::popover_section_chains(),
        TargetKind::Node => tr::popover_section_nodes(),
    };
    h_flex()
        .h(px(HEADING_H))
        .w_full()
        .items_end()
        // The row's own border and padding, so both texts start together.
        .px(px(9.))
        .pb_0p5()
        .text_size(BADGE_TEXT)
        .font_medium()
        .text_color(cx.theme().muted_foreground)
        .child(text)
        .into_any_element()
}

fn row(shared: &Rc<Shared>, index: usize, cx: &App) -> AnyElement {
    let Some(entity) = shared.entity.upgrade() else {
        return div().into_any_element();
    };
    let Some(row) = shared.rows.get(index) else {
        return div().into_any_element();
    };
    let facts = facts(entity.read(cx), &row.id, row.kind, shared.udp);
    let theme = cx.theme().clone();
    let picked = shared.selected.contains(&row.id);
    let off = disabled(shared.udp, shared.udp_enables, row);
    let enabling = shared.udp && picked && shared.enabling.contains(&row.id);
    let tag = row.fit.capability_tag(shared.udp, enabling);
    let tone = if off || enabling || (shared.udp && row.fit == RowFit::Node(UdpFit::Disabled)) {
        TagTone::Warning
    } else if row.kind != TargetKind::Node {
        TagTone::Accent
    } else {
        TagTone::Neutral
    };
    let node = row.kind == TargetKind::Node;
    let meta = match &facts.member {
        Some(member) => format!("{} · {}", row.protocol, n_tr::picker_now(member.clone())),
        None if node => short_protocol(&row.protocol).to_owned(),
        None => row.protocol.clone(),
    };
    let spoken = format!("{} · {meta} · {tag} · {}", row.name, facts.status);
    let extra = shared.extra.get(&row.id).cloned();

    let first = h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap_1p5()
        .child(
            div()
                // A node's protocol is short and stays whole; a long name
                // gives way to it.
                .map(|d| {
                    if node {
                        d.min_w_0()
                    } else {
                        d.max_w(relative(0.5))
                    }
                })
                .truncate()
                .text_size(BODY)
                .when(picked, |d| d.font_medium())
                .child(row.name.clone()),
        )
        .child(
            div()
                .map(|d| {
                    if node {
                        d.flex_shrink_0()
                    } else {
                        d.flex_1().min_w_0().truncate()
                    }
                })
                .text_size(CAPTION)
                .text_color(theme.muted_foreground)
                .child(meta),
        )
        .when(node, |line| line.child(div().flex_1()))
        .child(tag_pill(tag, tone, cx))
        .child(status(&facts, cx))
        .when_some(extra, |line, extra| {
            line.child(
                div()
                    .flex_shrink_0()
                    .text_size(CAPTION)
                    .text_color(theme.muted_foreground)
                    .child(extra),
            )
        })
        // The tick keeps its room, so the columns stay put.
        .child(
            div()
                .w(px(14.))
                .flex_shrink_0()
                .flex()
                .justify_center()
                .when(picked, |d| {
                    d.child(
                        Icon::new(AssetIcon::Check)
                            .with_size(px(13.))
                            .text_color(theme.primary),
                    )
                }),
        );
    let second = match &facts.spots {
        Some((exit, server)) => h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap_3()
            .child(spot(n_tr::col_exit(), exit, cx))
            .child(spot(n_tr::col_server(), server, cx)),
        None => h_flex()
            .w_full()
            .text_size(CAPTION)
            .text_color(theme.muted_foreground)
            .child(facts.status.clone()),
    };

    let pick = shared.on_pick.clone();
    let chosen = row.clone();
    let target = shared.entity.clone();
    let main = Button::new(SharedString::from(format!("upstream-row-{}", row.id)))
        .ghost()
        .flex_1()
        .min_w_0()
        .h(px(ROW_H - 2.))
        .px_2()
        .border_1()
        .border_color(if picked {
            theme.primary.opacity(0.6)
        } else {
            transparent_black()
        })
        .when(picked, |b| b.bg(theme.primary.opacity(0.14)))
        .toggled(picked)
        .disabled(off)
        .accessibility_label(spoken)
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap_0p5()
                .child(first)
                .child(second),
        )
        .on_click(move |event: &ClickEvent, window, cx| {
            let double = event.click_count() == 2;
            let _ = target.update(cx, |this, cx| {
                pick(this, &chosen, double, window, cx);
            });
        });

    let visit = shared.entity.clone();
    let id = row.id.clone();
    h_flex()
        .h(px(ROW_H))
        .w_full()
        .items_center()
        .gap_0p5()
        // Room for the scrollbar.
        .pr_2()
        .child(main)
        .child(
            icon_action(
                SharedString::from(format!("upstream-visit-{}", row.id)),
                AssetIcon::ArrowUpRight,
                n_tr::picker_open_node(),
            )
            .accessibility_label(format!("{} · {}", n_tr::picker_open_node(), row.name))
            .on_click(move |_, window, cx| {
                let id = id.clone();
                let _ = visit.update(cx, |this, cx| {
                    this.visit_upstream(Some(id), window, cx);
                });
            }),
        )
        .into_any_element()
}

fn status(facts: &Facts, cx: &App) -> Div {
    let theme = cx.theme();
    let color = match facts.health {
        Health::Up => theme.success,
        Health::Down => theme.danger,
        Health::Unknown => theme.muted_foreground,
    };
    h_flex()
        .flex_shrink_0()
        .max_w(px(120.))
        .items_center()
        .gap_1()
        .text_size(CAPTION)
        .child(div().size(px(6.)).rounded_full().flex_shrink_0().bg(color))
        .child(
            div()
                .min_w_0()
                .truncate()
                .when(facts.health == Health::Unknown, |d| {
                    d.text_color(theme.muted_foreground)
                })
                .child(facts.status.clone()),
        )
}

/// A node's protocol without the transports in brackets: the pill beside it
/// already says whether it carries TCP or UDP.
fn short_protocol(label: &str) -> &str {
    label.split(" (").next().unwrap_or(label)
}

/// "Exit IP 203.0.113.7 [flag] country region city", or why there is none.
fn spot(label: &'static str, spot: &Spot, cx: &App) -> Div {
    let theme = cx.theme();
    let line = h_flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap_1()
        .text_size(ip_places::PLACE_TEXT)
        .text_color(theme.muted_foreground)
        .child(div().flex_shrink_0().child(label));
    match spot {
        Spot::Missing(why) => line.child(div().min_w_0().truncate().child(*why)),
        Spot::At { ip, more, place } => {
            let address = if *more {
                format!("{ip} +1")
            } else {
                ip.to_string()
            };
            line.child(
                div()
                    .flex_shrink_0()
                    .max_w(relative(0.6))
                    .truncate()
                    .text_color(theme.foreground)
                    .child(address),
            )
            .when_some(place.as_ref(), |line, place| {
                line.child(ip_places::line(place, cx))
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{items, Item};
    use crate::ui::widgets::upstream_picker::{RowFit, TargetKind, UpstreamRow};

    fn row(id: &str, kind: TargetKind) -> UpstreamRow {
        UpstreamRow {
            id: id.into(),
            name: id.into(),
            protocol: String::new(),
            kind,
            fit: RowFit::Chain(false),
            tags: Vec::new(),
        }
    }

    #[test]
    fn kinds_are_listed_under_their_headings_and_empty_ones_dropped() {
        let rows = [
            row("tokyo", TargetKind::Node),
            row("chain", TargetKind::Chain),
        ];
        let shape = |query: &str| {
            items(&rows, query)
                .iter()
                .map(|item| match item {
                    Item::Heading(kind) => format!("{kind:?}"),
                    Item::Row(i) => rows[*i].id.clone(),
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(shape(""), ["Chain", "chain", "Node", "tokyo"]);
        assert_eq!(shape("tok"), ["Node", "tokyo"]);
        assert!(shape("none").is_empty());
    }
}
