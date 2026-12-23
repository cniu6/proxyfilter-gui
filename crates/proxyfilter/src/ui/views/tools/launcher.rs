//! The tool table: icon, name, purpose and what each tool already knows. The
//! status column only reads state that is in memory; it starts no query.
use super::{name, tr, PAGES};
use crate::i18n::wifi as wifi_tr;
use crate::ui::tokens::TOOL_ROW_H;
use crate::ui::widgets::dense_table::{self as dt, Col};
use crate::ui::{palette, ProxyFilterApp, ToolTab};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{h_flex, theme::ActiveTheme, Icon, Sizable, StyledExt};
use gpui_kit::*;
use proxyfilter_engine::connections::{lookup::role, lookup::SocketRole};

const COLS: [Col; 4] = [
    Col::grow_by(150., 1.),
    Col::grow_by(200., 2.),
    Col::grow_by(150., 1.2),
    Col::fixed(40.).end(),
];
/// Narrow windows drop the purpose; it stays in the row's accessible name.
const NARROW: [Col; 3] = [Col::grow(130.), Col::grow(130.), Col::fixed(40.).end()];

/// A tinted square behind an icon, shared by the table and the quick tools.
pub(super) fn icon_tile(icon: AssetIcon, accent: Hsla, cx: &App) -> Div {
    h_flex()
        .size(px(26.))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(crate::ui::tokens::ROW_RADIUS)
        .bg(palette::status_tint(accent, cx.theme().is_dark()))
        .child(Icon::new(icon).with_size(px(15.)).text_color(accent))
}

pub(super) fn render(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    let narrow = app.compact;
    let mut labels = vec![dt::label(tr::col_tool())];
    if !narrow {
        labels.push(dt::label(tr::col_purpose()));
    }
    labels.push(dt::label(tr::col_status()));
    labels.push(div().into_any_element());
    let cols: &[Col] = if narrow { &NARROW } else { &COLS };
    dt::frame(cx)
        .flex_none()
        .min_h(px(0.))
        .child(dt::header(cols, labels, cx))
        .children(PAGES.map(|tool| row(tool, cols, app, cx)))
}

fn row(
    tool: ToolTab,
    cols: &[Col],
    app: &ProxyFilterApp,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let theme = cx.theme();
    let (icon, accent, purpose) = match tool {
        ToolTab::Home | ToolTab::Sockets => (
            AssetIcon::EthernetPort,
            theme.chart_1,
            tr::sockets_purpose(),
        ),
        ToolTab::Wifi => (AssetIcon::Wifi, theme.chart_2, tr::wifi_purpose()),
        ToolTab::Ip => (AssetIcon::Globe, theme.chart_4, tr::ip_purpose()),
        ToolTab::Offline => (AssetIcon::Calculator, theme.chart_3, tr::address_purpose()),
    };
    let status = status(tool, app);
    let mut cells = vec![h_flex()
        .min_w_0()
        .gap_2p5()
        .items_center()
        .child(icon_tile(icon, accent, cx))
        .child(div().min_w_0().truncate().font_medium().child(name(tool)))
        .into_any_element()];
    if cols.len() == COLS.len() {
        cells.push(dt::muted(purpose, cx).into_any_element());
    }
    cells.push(
        div()
            .min_w_0()
            .truncate()
            .child(status.clone())
            .into_any_element(),
    );
    cells.push(
        Icon::new(AssetIcon::ChevronRight)
            .with_size(px(16.))
            .text_color(theme.muted_foreground)
            .into_any_element(),
    );
    let mut line = dt::row(("tool-row", tool as usize), false, false, cx)
        .h(TOOL_ROW_H)
        .tab_index(0)
        .role(Role::Button)
        .aria_label(format!("{} · {purpose} · {status}", tr::open(name(tool))))
        .focus_visible(|style| style.border_1().border_color(theme.primary))
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| {
            this.show_tool(tool);
            cx.notify();
        }));
    for (col, cell) in cols.iter().zip(cells) {
        line = line.child(dt::cell(*col).child(cell));
    }
    line
}

fn status(tool: ToolTab, app: &ProxyFilterApp) -> SharedString {
    match tool {
        ToolTab::Home | ToolTab::Sockets => sockets(app),
        ToolTab::Wifi => wifi(app),
        ToolTab::Ip => own_address(app),
        ToolTab::Offline => tr::address_status().into(),
    }
}

fn sockets(app: &ProxyFilterApp) -> SharedString {
    match (&app.port_lookup.snapshot, app.port_lookup.error) {
        (_, Some(error)) => error.label().into(),
        (Some(table), None) => {
            let listening = table
                .items
                .iter()
                .filter(|item| role(item) == SocketRole::Listen)
                .count();
            tr::sockets_status(listening, table.items.len()).into()
        }
        (None, None) => tr::sockets_reading().into(),
    }
}

/// The joined network when a poll has already seen one, else the auto-connect
/// switch. Reading either makes no system call.
fn wifi(app: &ProxyFilterApp) -> SharedString {
    let Some(controller) = app.wifi.controller_ref() else {
        return tr::sockets_reading().into();
    };
    let joined = controller
        .snapshot()
        .adapters
        .into_iter()
        .find_map(|adapter| adapter.connected_ssid);
    match joined {
        Some(ssid) => wifi_tr::connected_to(ssid).into(),
        None if controller.status().enabled => tr::wifi_auto_on().into(),
        None => tr::wifi_auto_off().into(),
    }
}

fn own_address(app: &ProxyFilterApp) -> SharedString {
    let ips = app.core.own_ips();
    let known: Vec<String> = [ips.v4, ips.v6]
        .into_iter()
        .flatten()
        .map(|ip| ip.to_string())
        .collect();
    if ips.running {
        tr::waiting().into()
    } else if known.is_empty() {
        tr::ip_unchecked().into()
    } else {
        known.join(" · ").into()
    }
}
