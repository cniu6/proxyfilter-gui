//! The dropdown around the panel: a trigger, and which one is open. Only one
//! picker is open at a time, and its search and scroll live on the app so the
//! node page can be visited and the same picker found open on the way back.
use super::facts::facts;
use super::panel::{self, Panel, PanelState};
use super::{collect_rows, UpstreamRow};
use crate::i18n::nodes as tr;
use crate::ui::tokens::{BODY, CAPTION, CONTROL_H};
use crate::ui::views::ip_places;
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::button::Button;
use gpui_kit::component::popover::Popover;
use gpui_kit::component::theme::ActiveTheme;
use gpui_kit::component::{h_flex, Disableable, Icon, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::rc::Rc;

/// The one open picker.
pub(crate) struct Menu {
    pub key: SharedString,
    pub panel: PanelState,
}

/// A trigger that opens the panel `build` describes. `build` runs each time
/// the open picker is drawn, so it shows the app as it is now.
pub(crate) fn dropdown(
    app: &ProxyFilterApp,
    key: impl Into<SharedString>,
    trigger: Button,
    disabled: bool,
    build: impl Fn(&ProxyFilterApp, &WeakEntity<ProxyFilterApp>, &App) -> Panel + 'static,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    if disabled {
        return div().min_w_0().max_w_full().child(trigger.disabled(true));
    }
    let key: SharedString = key.into();
    let is_open = app.upstream_menu.as_ref().is_some_and(|m| m.key == key);
    let width = panel::width(app);
    let entity = cx.entity().downgrade();
    let changed = entity.clone();
    let changed_key = key.clone();
    let shown_key = key.clone();
    let build = Rc::new(build);
    div().min_w_0().max_w_full().child(
        Popover::new(SharedString::from(format!("upstream-menu-{key}")))
            .anchor(Anchor::TopLeft)
            .offset(px(4.))
            .overlay_closable(true)
            .open(is_open)
            .p_2p5()
            .w(width)
            .trigger(trigger)
            .on_open_change(move |open, window, cx| {
                let key = changed_key.clone();
                let _ = changed.update(cx, |app, cx| {
                    if *open {
                        let panel = PanelState::new(window, cx);
                        app.upstream_menu = Some(Menu { key, panel });
                    } else if app.upstream_menu.as_ref().is_some_and(|m| m.key == key) {
                        app.upstream_menu = None;
                    }
                    cx.notify();
                });
            })
            .content(move |_, _, cx| {
                let Some(app) = entity.upgrade() else {
                    return div().into_any_element();
                };
                let app = app.read(cx);
                let Some(menu) = app.upstream_menu.as_ref().filter(|m| m.key == shown_key) else {
                    return div().into_any_element();
                };
                let panel = build(app, &entity, cx);
                panel::render(app, &entity, &menu.panel, panel, cx).into_any_element()
            }),
    )
}

/// The trigger of a form field: the choice with its latency and exit place,
/// or what to do when nothing is chosen yet.
pub(crate) fn field_trigger(
    app: &ProxyFilterApp,
    id: impl Into<ElementId>,
    selected: Option<&UpstreamRow>,
    placeholder: &'static str,
    cx: &App,
) -> Button {
    let theme = cx.theme();
    let content = h_flex().w_full().min_w_0().items_center().gap_2();
    let (content, spoken) = match selected {
        Some(row) => {
            let facts = facts(app, &row.id, row.kind, false);
            let place = facts.spots.as_ref().and_then(|(exit, _)| exit.place());
            let content = content
                .child(
                    div()
                        .max_w(relative(0.45))
                        .truncate()
                        .text_size(BODY)
                        .child(row.name.clone()),
                )
                .child(
                    div()
                        .flex_shrink(1.)
                        .min_w_0()
                        .truncate()
                        .text_size(CAPTION)
                        .text_color(theme.muted_foreground)
                        .child(row.protocol.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .justify_end()
                        .when_some(place, |room, place| room.child(ip_places::line(place, cx))),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(CAPTION)
                        .text_color(theme.muted_foreground)
                        .child(facts.status.clone()),
                );
            (content, format!("{} · {}", row.name, row.protocol))
        }
        None => (
            content.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(BODY)
                    .text_color(theme.muted_foreground)
                    .child(placeholder),
            ),
            placeholder.to_owned(),
        ),
    };
    Button::new(id)
        .w_full()
        .h(CONTROL_H)
        .px_2p5()
        .accessibility_label(spoken)
        .child(
            content.child(
                Icon::new(AssetIcon::ChevronDown)
                    .with_size(px(13.))
                    .flex_shrink_0()
                    .text_color(theme.muted_foreground),
            ),
        )
}

/// A form field that holds one group, chain or node; `udp` when the choice
/// has to carry UDP.
pub(crate) fn single_field(
    app: &ProxyFilterApp,
    key: &'static str,
    selected: Option<&str>,
    udp: bool,
    on_pick: fn(&mut ProxyFilterApp, String),
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let rows = collect_rows(&app.core.config.read());
    let current = rows.iter().find(|row| Some(row.id.as_str()) == selected);
    let trigger = field_trigger(
        app,
        SharedString::from(format!("{key}-trigger")),
        current,
        tr::picker_choose(),
        cx,
    );
    let selected = selected.map(str::to_owned);
    let field = dropdown(
        app,
        key,
        trigger,
        false,
        move |app, _, _| {
            let mut panel = Panel::new(
                collect_rows(&app.core.config.read()),
                Rc::new(move |this, row, _, _, cx| {
                    this.upstream_menu = None;
                    on_pick(this, row.id.clone());
                    cx.notify();
                }),
            );
            panel.udp = udp;
            panel.selected = selected.iter().cloned().collect();
            panel
        },
        cx,
    );
    div().w_full().max_w(px(640.)).child(field)
}
