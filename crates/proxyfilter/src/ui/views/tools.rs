//! The tools page: a table of the larger tools on top and quick one-step tools
//! below it. A row opens its tool in place, with a way back to the table. Each
//! tool keeps its own drafts, and opening a tool never starts a public probe.
mod convert;
mod launcher;
mod quick;
mod state;

use crate::i18n::{shell as names, tools as tr};
use crate::ui::{
    widgets::{control::ControlExt, segmented::segmented_wrap},
    NavTab, ProxyFilterApp, ToolTab,
};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, v_flex,
};
use gpui_kit::*;

pub(in crate::ui) use state::State;

/// The tools with a page of their own, in table and tab order.
const PAGES: [ToolTab; 4] = [
    ToolTab::Sockets,
    ToolTab::Wifi,
    ToolTab::Ip,
    ToolTab::Offline,
];

fn name(tool: ToolTab) -> &'static str {
    match tool {
        ToolTab::Home => names::network_tools(),
        ToolTab::Sockets => names::sockets(),
        ToolTab::Wifi => names::wifi_tools(),
        ToolTab::Ip => names::ip_tools(),
        ToolTab::Offline => names::ip_calc(),
    }
}

pub(in crate::ui) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let page = v_flex().w_full().min_w_0().gap_3();
    let body = match app.tool_tab {
        ToolTab::Home => {
            return page
                .child(launcher::render(app, cx))
                .child(quick::render(app, cx))
        }
        ToolTab::Sockets => super::port_lookup::render(app, cx),
        ToolTab::Wifi => super::wifi::render(app, cx),
        ToolTab::Ip => super::ip_info::render(app, cx),
        ToolTab::Offline => super::port_lookup::offline(app, cx),
    };
    page.child(switcher(app, cx)).child(body)
}

/// Back to the table, plus a direct jump between the tool pages.
fn switcher(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    h_flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(
            Button::new("tools-home")
                .ghost()
                .icon(AssetIcon::ArrowLeft)
                .text_label(tr::all_tools())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.show_tool(ToolTab::Home);
                    cx.notify();
                })),
        )
        .child(segmented_wrap(
            "network-tools",
            &PAGES.map(|tool| (tool, name(tool))),
            app.tool_tab,
            |app, next, _, _| app.show_tool(next),
            cx,
        ))
}

impl ProxyFilterApp {
    /// Switch inside the tools page; every tool starts at its own top.
    pub(in crate::ui) fn show_tool(&mut self, tool: ToolTab) {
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
