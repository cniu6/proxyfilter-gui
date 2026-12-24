//! Render side of the connection picker: entry buttons and the tabbed panel
//! chrome. Row bodies live in `conn_rows`, the condition bar in `conn_bar`.
use super::connections::ConnTab;
use super::{conn_bar, conn_rows};
use crate::i18n::rules::pickers as tr;
use crate::ui::widgets::control::{search_input, ControlExt};
use crate::ui::widgets::motion::enter;
use crate::ui::ProxyFilterApp;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, v_flex, Disableable,
};
use gpui_kit::*;

/// 【最近连接】【系统连接】 entry buttons, shared by the editor's ③ section
/// and the list toolbar. Callers hide them while a draft is open on the list.
pub(in crate::ui::views::rules) fn picker_buttons(
    _app: &ProxyFilterApp,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    h_flex()
        .gap_1()
        .items_center()
        .flex_wrap()
        .child(entry("conn-open-recent", tr::recent(), ConnTab::Recent, cx))
        .child(entry(
            "conn-open-system",
            tr::system_connections(),
            ConnTab::System,
            cx,
        ))
}

fn entry(
    id: &'static str,
    label: &'static str,
    tab: ConnTab,
    cx: &Context<ProxyFilterApp>,
) -> Button {
    Button::new(id)
        .text_label(label)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.open_connections(tab, cx);
        }))
}

/// The open panel body, or `None` while the picker is closed. `has_draft`
/// picks 【加入草稿】 over 【用它新建规则】 in the condition bar.
pub(in crate::ui::views::rules) fn panel(
    app: &ProxyFilterApp,
    has_draft: bool,
    cx: &Context<ProxyFilterApp>,
) -> Option<Div> {
    if !app.rule_screen.connections.open {
        return None;
    }
    Some(body(app, has_draft, cx))
}

fn body(app: &ProxyFilterApp, has_draft: bool, cx: &Context<ProxyFilterApp>) -> Div {
    let mut panel = v_flex().gap_2().child(header(app, cx));
    let tab = app.rule_screen.connections.tab;
    let rows = match tab {
        ConnTab::Recent => div().child(conn_rows::recent_body(app, cx)),
        ConnTab::System => div().child(conn_rows::system_body(app, cx)),
    };
    panel = panel.child(enter("conn-picker-rows", tab as u64, rows));
    if let Some(bar) = conn_bar::condition_bar(app, has_draft, cx) {
        panel = panel.child(bar);
    }
    panel
}

fn header(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    let conn = &app.rule_screen.connections;
    let tabs = h_flex()
        .gap_1()
        .items_center()
        .child(tab_button(
            "conn-tab-recent",
            tr::local_recent(),
            ConnTab::Recent,
            conn.tab == ConnTab::Recent,
            cx,
        ))
        .child(tab_button(
            "conn-tab-system",
            tr::system_connections(),
            ConnTab::System,
            conn.tab == ConnTab::System,
            cx,
        ));
    let search = v_flex().flex_1().min_w(px(160.)).child(search_input(
        &conn.search_field().entity(),
        tr::search_connections(),
    ));
    let mut controls = h_flex().gap_1().items_center();
    if conn.tab == ConnTab::System {
        controls = controls.child(
            Button::new("conn-reread")
                .ghost()
                .text_label(crate::i18n::rules::reread())
                .disabled(
                    conn.busy() || !cfg!(any(windows, target_os = "linux", target_os = "macos")),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.read_connections(true, cx);
                })),
        );
    }
    controls = controls.child(
        Button::new("conn-dismiss")
            .ghost()
            .text_label(crate::i18n::rules::close_processes())
            .on_click(cx.listener(|this, _, _, cx| {
                this.rule_screen.connections.dismiss();
                cx.notify();
            })),
    );
    h_flex()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(tabs)
        .child(search)
        .child(controls)
}

fn tab_button(
    id: &'static str,
    label: &'static str,
    tab: ConnTab,
    active: bool,
    cx: &Context<ProxyFilterApp>,
) -> Button {
    let button = Button::new(id).text_label(label);
    let styled = if active { button.primary() } else { button };
    styled.on_click(cx.listener(move |this, _, _, cx| {
        this.open_connections(tab, cx);
    }))
}
