//! Keep each tool's drafts separate and do not launch public probes on navigation.
use crate::i18n::shell as tr;
use crate::ui::{widgets::segmented::segmented_wrap, NavTab, ProxyFilterApp, ToolTab};
use gpui_kit::{component::v_flex, *};

pub(in crate::ui) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let tabs = segmented_wrap(
        "network-tools",
        &[
            (ToolTab::Sockets, tr::sockets()),
            (ToolTab::Wifi, tr::wifi_tools()),
            (ToolTab::Ip, tr::ip_tools()),
            (ToolTab::Offline, tr::ip_calc()),
        ],
        app.tool_tab,
        |app, next, _, _| {
            app.tool_tab = next;
            app.page_scrolls.reset(NavTab::Tools);
        },
        cx,
    );
    let body = match app.tool_tab {
        ToolTab::Sockets => super::port_lookup::render(app, cx),
        ToolTab::Wifi => super::wifi::render(app, cx),
        ToolTab::Ip => super::ip_info::render(app, cx),
        ToolTab::Offline => super::port_lookup::offline(app, cx),
    };
    v_flex().w_full().min_w_0().gap_3().child(tabs).child(body)
}

impl ProxyFilterApp {
    pub(in crate::ui) fn inspect_port(
        &mut self,
        port: u16,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate(NavTab::Tools);
        self.tool_tab = ToolTab::Sockets;
        self.page_scrolls.reset(NavTab::Tools);
        self.port_lookup.search_port(port, window, cx);
        self.tick_port_lookup(window, cx);
        cx.notify();
    }
}
