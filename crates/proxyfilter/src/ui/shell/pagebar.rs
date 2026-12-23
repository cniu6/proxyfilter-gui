//! What the open page can do, always in the same corner: how it is shown,
//! pausing, the window finder and one menu for everything used less often.
use super::{NavTab, ProxyFilterApp};
use crate::i18n::{connections as conn_tr, desk as tr, rules::programs, shell as shell_tr};
use crate::ui::prefs::{BandMode, NavPlace, ThemeChoice};
use crate::ui::views::batch_io::{self, BatchIoKind};
use crate::ui::views::connections::{self, ViewKind};
use crate::ui::views::rules::proc_modal;
use crate::ui::widgets::segmented::segmented_icons;
use crate::ui::{palette, tokens, ToolTab};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::Button,
    h_flex,
    menu::{DropdownMenu, PopupMenu, PopupMenuItem},
    theme::ActiveTheme,
    tooltip::Tooltip,
    Icon, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// The controls and the room they take, so the tabs know what is left.
pub(super) struct Controls {
    pub row: Div,
    pub width: f32,
}

const GAP: f32 = 6.;
const SIDE: f32 = 32.;

/// Two rems, as tall as a button at every interface scale.
const TOOL_W: Rems = rems(2.);

/// One square 32 px button of the page bar; `on` marks a toggle in effect.
pub(in crate::ui) fn tool(
    id: &'static str,
    icon: AssetIcon,
    tip: impl Into<SharedString>,
    on: bool,
    cx: &App,
) -> Button {
    let theme = cx.theme();
    let tip = tip.into();
    Button::new(id)
        .w(TOOL_W)
        .px_0()
        .icon(Icon::new(icon).with_size(px(16.)))
        .tooltip(tip.clone())
        .accessibility_label(tip)
        .when(on, |button| {
            button
                .border_color(theme.primary)
                .bg(palette::status_tint(theme.primary, theme.is_dark()))
                .text_color(theme.primary)
        })
}

fn divider(cx: &App) -> Div {
    div()
        .w(px(1.))
        .h(px(18.))
        .mx_1()
        .flex_shrink_0()
        .bg(cx.theme().border)
}

type Act = fn(&mut ProxyFilterApp, &mut Window, &mut Context<ProxyFilterApp>);

fn run(
    app: &WeakEntity<ProxyFilterApp>,
    act: impl Fn(&mut ProxyFilterApp, &mut Window, &mut Context<ProxyFilterApp>) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let app = app.clone();
    move |_, window, cx| {
        let _ = app.update(cx, |app, cx| {
            act(app, window, cx);
            cx.notify();
        });
    }
}

impl ProxyFilterApp {
    pub(super) fn page_controls(&self, cx: &mut Context<Self>) -> Controls {
        let mut items: Vec<AnyElement> = Vec::new();
        let mut width = 0.;
        if self.busy().is_none() && self.active_tab == NavTab::Connections {
            items.push(
                segmented_icons(
                    "conn-view",
                    &[
                        (ViewKind::List, AssetIcon::List, tr::view_list()),
                        (ViewKind::Programs, AssetIcon::ListTree, tr::view_apps()),
                        (ViewKind::Log, AssetIcon::FileText, conn_tr::logs()),
                    ],
                    self.conn_view_kind(),
                    |this, kind, _, _| this.show_conn_view(kind),
                    cx,
                )
                .into_any_element(),
            );
            width += 104. + GAP;
            if self.conn_view_kind() == ViewKind::Programs {
                let all_open = connections::all_open(self, cx);
                let (icon, tip) = if all_open {
                    (AssetIcon::ListCollapse, tr::fold_all())
                } else {
                    (AssetIcon::ChevronsDown, tr::unfold_all())
                };
                items.push(
                    tool("conn-fold-all", icon, tip, false, cx)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            connections::fold_all(this, all_open, cx);
                            cx.notify();
                        }))
                        .into_any_element(),
                );
                width += SIDE + GAP;
            }
            items.push(divider(cx).into_any_element());
            width += 9. + GAP;
        }
        let detailed = match self.active_tab {
            NavTab::Connections => true,
            NavTab::Rules => self.rules_listed(),
            _ => false,
        };
        if self.busy().is_none() && detailed {
            items.push(
                tool(
                    "details-toggle",
                    AssetIcon::PanelRight,
                    tr::details(),
                    self.desk.details,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    let shown = !this.desk.details;
                    this.set_details(shown);
                    cx.notify();
                }))
                .into_any_element(),
            );
            width += SIDE + GAP;
        }
        if matches!(self.active_tab, NavTab::Overview | NavTab::Connections) {
            let paused = self.desk.paused;
            let (icon, tip) = if paused {
                (AssetIcon::Play, tr::resume())
            } else {
                (AssetIcon::Pause, tr::pause())
            };
            items.push(
                tool("refresh-pause", icon, tip, paused, cx)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_refresh();
                        cx.notify();
                    }))
                    .into_any_element(),
            );
            width += SIDE + GAP;
        }
        items.push(self.finder(cx).into_any_element());
        items.push(self.more_menu(cx).into_any_element());
        width += 2. * SIDE + GAP;
        Controls {
            row: h_flex()
                .flex_shrink_0()
                .items_center()
                .gap(px(GAP))
                .children(items),
            width,
        }
    }

    pub(in crate::ui) fn toggle_refresh(&mut self) {
        self.desk.paused = !self.desk.paused;
        self.take_snapshot();
    }

    /// Press, move onto any window and release: its program opens in the
    /// picker with its helpers. A plain click opens the picker to choose there.
    fn finder(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = cx.theme();
        let hover = theme.secondary_hover;
        div()
            .id("window-finder")
            .role(Role::Button)
            .aria_label(programs::target_button())
            .size(TOOL_W)
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(tokens::ROW_RADIUS)
            .border_1()
            .border_color(theme.input)
            .bg(theme.secondary)
            .text_color(theme.foreground)
            .cursor_grab()
            .hover(move |s| s.bg(hover))
            .tooltip(|window, cx| Tooltip::new(tr::locate()).build(window, cx))
            .child(Icon::new(AssetIcon::Crosshair).with_size(px(16.)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    proc_modal::find_window(this, window, cx);
                }),
            )
    }

    fn more_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let app = cx.weak_entity();
        tool("page-more", AssetIcon::Ellipsis, tr::more(), false, cx).dropdown_menu_with_anchor(
            Anchor::TopRight,
            move |menu, window, cx| {
                let Some(entity) = app.upgrade() else {
                    return menu;
                };
                let menu = page_items(menu.min_w(px(200.)), &app, &entity, window, cx);
                common_items(menu, &app, &entity, window, cx)
            },
        )
    }
}

/// Entries of the open page only.
fn page_items(
    mut menu: PopupMenu,
    app: &WeakEntity<ProxyFilterApp>,
    entity: &Entity<ProxyFilterApp>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let this = entity.read(cx);
    let (tab, band) = (this.active_tab, this.desk.band);
    let listed = this.tool_tab == ToolTab::Home;
    match tab {
        NavTab::Connections => {
            menu = menu.item(
                PopupMenuItem::new(tr::export_csv()).on_click(run(app, |app, window, cx| {
                    connections::export_csv(app, window, cx)
                })),
            );
            let weak = app.clone();
            menu = menu.submenu(tr::band(), window, cx, move |menu, _, _| {
                [
                    (BandMode::Auto, tr::auto()),
                    (BandMode::Always, tr::always()),
                    (BandMode::Never, tr::never()),
                ]
                .into_iter()
                .fold(menu, |menu, (mode, label)| {
                    menu.item(
                        PopupMenuItem::new(label)
                            .checked(band == mode)
                            .on_click(run(&weak, move |app, _, _| app.set_band(mode))),
                    )
                })
            });
            reset_columns(menu, app, connections::table::KEY)
        }
        NavTab::Rules if entity.read(cx).rules_listed() => {
            let menu = batch_text(menu, app, BatchIoKind::Rules);
            reset_columns(menu, app, crate::ui::views::rules::TABLE)
        }
        NavTab::Proxies => {
            let menu = batch_text(menu, app, BatchIoKind::Proxies);
            reset_columns(menu, app, crate::ui::views::proxies::TABLE)
        }
        NavTab::Tools if !listed => menu
            .item(
                PopupMenuItem::new(crate::i18n::tools::all_tools())
                    .on_click(run(app, |app, _, _| app.show_tool(ToolTab::Home))),
            )
            .item(PopupMenuItem::separator()),
        _ => menu,
    }
}

fn reset_columns(
    menu: PopupMenu,
    app: &WeakEntity<ProxyFilterApp>,
    table: &'static str,
) -> PopupMenu {
    menu.item(
        PopupMenuItem::new(tr::reset_cols()).on_click(run(app, move |app, _, _| {
            app.desk.tables.reset(table);
            app.save_ui_prefs();
        })),
    )
    .item(PopupMenuItem::separator())
}

/// Copy the page's entries as text, or paste some in.
fn batch_text(menu: PopupMenu, app: &WeakEntity<ProxyFilterApp>, kind: BatchIoKind) -> PopupMenu {
    menu.item(
        PopupMenuItem::new(crate::i18n::batch_io::copy_export())
            .on_click(run(app, move |app, _, cx| {
                batch_io::request_copy(app, kind, cx)
            })),
    )
    .item(
        PopupMenuItem::new(crate::i18n::batch_io::paste_import())
            .on_click(run(app, move |app, window, cx| {
                batch_io::open(app, kind, window, cx)
            })),
    )
}

/// Entries every page has.
fn common_items(
    menu: PopupMenu,
    app: &WeakEntity<ProxyFilterApp>,
    entity: &Entity<ProxyFilterApp>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let (theme, nav) = {
        let this = entity.read(cx);
        (this.theme, this.desk.nav)
    };
    let weak = app.clone();
    let menu = menu.submenu(shell_tr::theme(), window, cx, move |menu, _, _| {
        [
            (ThemeChoice::System, shell_tr::theme_auto()),
            (ThemeChoice::Light, shell_tr::theme_light()),
            (ThemeChoice::Dark, shell_tr::theme_dark()),
        ]
        .into_iter()
        .fold(menu, |menu, (choice, label)| {
            menu.item(
                PopupMenuItem::new(label)
                    .checked(theme == choice)
                    .on_click(run(&weak, move |app, window, cx| {
                        app.set_theme(choice, window, cx)
                    })),
            )
        })
    });
    let weak = app.clone();
    let menu = menu.submenu(tr::nav_place(), window, cx, move |menu, _, _| {
        [
            (NavPlace::Top, tr::nav_top()),
            (NavPlace::Side, tr::nav_side()),
        ]
        .into_iter()
        .fold(menu, |menu, (place, label)| {
            menu.item(
                PopupMenuItem::new(label)
                    .checked(nav == place)
                    .on_click(run(&weak, move |app, _, _| app.set_nav_place(place))),
            )
        })
    });
    let shortcuts: Act = |app, _, _| app.desk.shortcuts_open = true;
    menu.item(PopupMenuItem::new(tr::shortcuts()).on_click(run(app, shortcuts)))
}
