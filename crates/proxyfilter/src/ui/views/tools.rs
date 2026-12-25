//! The tools page: a strip of tabs, one tool to a tab. Each tool keeps its own
//! drafts while the others are open, and opening a tab never starts a public
//! probe.
mod convert;
mod quick;
mod state;

use crate::i18n::{shell as names, tools as tr};
use crate::ui::widgets::motion::enter;
use crate::ui::{widgets::segmented::segmented_tabs, NavTab, ProxyFilterApp, ToolTab};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

pub(in crate::ui) use state::State;

/// Every tool in tab order: the ones that look at this machine and its
/// networks first, then plain conversions.
const TABS: [ToolTab; 11] = [
    ToolTab::Sockets,
    ToolTab::Wifi,
    ToolTab::Ip,
    ToolTab::Dns,
    ToolTab::PortCheck,
    ToolTab::Subnet,
    ToolTab::Endpoint,
    ToolTab::Encoding,
    ToolTab::Random,
    ToolTab::Time,
    ToolTab::Speed,
];

fn tab(tool: ToolTab) -> (AssetIcon, &'static str) {
    match tool {
        ToolTab::Sockets => (AssetIcon::EthernetPort, names::sockets()),
        ToolTab::Wifi => (AssetIcon::Wifi, names::wifi_tools()),
        ToolTab::Ip => (AssetIcon::Globe, names::ip_tools()),
        ToolTab::Subnet => (AssetIcon::Calculator, tr::tab_subnet()),
        ToolTab::Endpoint => (AssetIcon::ArrowUpDown, tr::tab_endpoint()),
        ToolTab::Dns => (AssetIcon::Search, tr::dns_title()),
        ToolTab::PortCheck => (AssetIcon::PlugZap, tr::port_title()),
        ToolTab::Encoding => (AssetIcon::Binary, tr::tab_code()),
        ToolTab::Random => (AssetIcon::KeyRound, tr::tab_random()),
        ToolTab::Time => (AssetIcon::Clock, tr::tab_time()),
        ToolTab::Speed => (AssetIcon::Gauge, tr::tab_speed()),
    }
}

pub(in crate::ui) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let options = TABS.map(|tool| {
        let (icon, name) = tab(tool);
        (tool, icon, name)
    });
    let tabs = segmented_tabs(
        "network-tools",
        &options,
        app.tool_tab,
        app.content_w,
        |app, next, _, _| app.show_tool(next),
        cx,
    );
    let body = match app.tool_tab {
        ToolTab::Sockets => super::port_lookup::render(app, cx),
        ToolTab::Wifi => super::wifi::render(app, cx),
        ToolTab::Ip => super::ip_info::render(app, cx),
        ToolTab::Subnet => super::port_lookup::subnet(app, cx),
        ToolTab::Endpoint => super::port_lookup::endpoint(app, cx),
        ToolTab::Dns => quick::dns(app, cx),
        ToolTab::PortCheck => quick::port(app, cx),
        ToolTab::Encoding => quick::code(app, cx),
        ToolTab::Random => quick::random(app, cx),
        ToolTab::Time => quick::time(app, cx),
        ToolTab::Speed => quick::speed(app, cx),
    };
    let fill = app.tool_tab == ToolTab::Sockets && app.tables_fill();
    let body = enter(
        "tools-body",
        app.tool_tab as u64,
        v_flex()
            .w_full()
            .min_w_0()
            .when(fill, |v| v.flex_1().min_h_0())
            .child(body),
    );
    v_flex()
        .w_full()
        .min_w_0()
        .when(fill, |v| v.flex_1().min_h_0())
        .gap_3()
        .child(tabs)
        .child(body)
}

impl ProxyFilterApp {
    /// Switch inside the tools page; every tool starts at its own top.
    pub(in crate::ui) fn show_tool(&mut self, tool: ToolTab) {
        if tool != ToolTab::Sockets {
            self.port_lookup.clear_hover();
        }
        self.tool_tab = tool;
        self.page_scrolls.reset(NavTab::Tools);
    }

    pub(in crate::ui) fn inspect_port(
        &mut self,
        port: u16,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate(NavTab::Tools);
        self.show_tool(ToolTab::Sockets);
        self.port_lookup.search_port(port, window, cx);
        self.tick_port_lookup(window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{tab, TABS};
    use crate::i18n::{with_locale, Locale};
    use std::collections::HashSet;

    #[test]
    fn every_tab_has_its_own_name_in_every_language() {
        for locale in Locale::ALL {
            with_locale(locale, || {
                let names: HashSet<_> = TABS.iter().map(|tool| tab(*tool).1).collect();
                assert_eq!(names.len(), TABS.len(), "{locale:?}");
            });
        }
    }
}
