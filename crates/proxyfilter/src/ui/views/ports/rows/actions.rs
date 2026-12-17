//! Port row buttons, editor navigation and on-demand state changes.
use super::*;
pub(super) fn actions(
    row: Stateful<Div>,
    port: &ProxyPort,
    index: usize,
    total: usize,
    running: bool,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let id = port.id.clone();
    let edit_id = id.clone();
    let copy_id = id.clone();
    let delete_id = id.clone();
    let up_id = id.clone();
    let down_id = id.clone();
    let a11y_name = port.name.clone();
    let a11y_edit = a11y_name.clone();
    let a11y_copy = a11y_name.clone();
    let a11y_inspect = a11y_name.clone();
    let a11y_delete = a11y_name.clone();
    let port_number = port
        .listen_addr
        .rsplit(':')
        .next()
        .and_then(|s| s.trim_end_matches(']').parse::<u16>().ok());
    row.child(
        h_flex()
            .gap_1p5()
            .items_center()
            .flex_wrap()
            .justify_end()
            .child(
                Button::new(("port-move-up", index))
                    .dense()
                    .ghost()
                    .icon(AssetIcon::ArrowUp)
                    .accessibility_label(format!("{} · {}", tr::move_up(), port.name))
                    .tooltip(tr::move_up())
                    .disabled(index == 0)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        reorder_by(this, &up_id, MoveDir::Up, window, cx);
                    })),
            )
            .child(
                Button::new(("port-move-down", index))
                    .dense()
                    .ghost()
                    .icon(AssetIcon::ArrowDown)
                    .accessibility_label(format!("{} · {}", tr::move_down(), port.name))
                    .tooltip(tr::move_down())
                    .disabled(index + 1 >= total)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        reorder_by(this, &down_id, MoveDir::Down, window, cx);
                    })),
            )
            .child(
                Button::new(("port-start", index))
                    .dense()
                    .ghost()
                    .icon(if running {
                        AssetIcon::Square
                    } else {
                        AssetIcon::Play
                    })
                    .accessibility_label(format!(
                        "{} · {}",
                        if running { tr::stop() } else { tr::start() },
                        a11y_name
                    ))
                    .tooltip(if running { tr::stop() } else { tr::start() })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        toggle(this, &id, running, window, cx)
                    })),
            )
            .child(
                Button::new(("port-edit", index))
                    .dense()
                    .ghost()
                    .icon(AssetIcon::SquarePen)
                    .accessibility_label(format!("{} · {}", tr::edit(), a11y_edit))
                    .tooltip(tr::edit())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        open_editor(this, Some(&edit_id), window, cx)
                    })),
            )
            .child(
                Button::new(("port-copy", index))
                    .disabled(total >= MAX_PROXY_PORTS)
                    .dense()
                    .ghost()
                    .icon(AssetIcon::Copy)
                    .accessibility_label(format!("{} · {}", tr::copy(), a11y_copy))
                    .tooltip(tr::copy())
                    .on_click(
                        cx.listener(move |this, _, window, cx| copy(this, &copy_id, window, cx)),
                    ),
            )
            .child(
                Button::new(("port-inspect", index))
                    .dense()
                    .ghost()
                    .icon(AssetIcon::Info)
                    .accessibility_label(format!("{} · {}", tr::inspect(), a11y_inspect))
                    .tooltip(tr::inspect())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(port) = port_number {
                            this.inspect_port(port, window, cx);
                        }
                    })),
            )
            .child(
                Button::new(("port-delete", index))
                    .dense()
                    .ghost()
                    .icon(AssetIcon::Trash)
                    .accessibility_label(format!("{} · {}", tr::delete(), a11y_delete))
                    .tooltip(tr::delete())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let ids = [delete_id.clone()].into_iter().collect();
                        this.ports.pending = Some(Pending::Delete {
                            ids,
                            revision: this.core.config_revision(),
                        });
                        cx.notify();
                    })),
            ),
    )
}

fn open_editor(
    this: &mut ProxyFilterApp,
    id: Option<&str>,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let (revision, cfg) = this.core.config_snapshot();
    let source = id.and_then(|id| cfg.proxy_ports.iter().find(|p| p.id == id));
    this.ports.draft = Some(super::super::model::Draft::new(
        source, revision, window, cx,
    ));
    this.page_scrolls.reset(crate::ui::NavTab::Ports);
    this.ports.error = None;
    this.ports.pending = None;
    cx.notify();
}

fn copy(
    this: &mut ProxyFilterApp,
    id: &str,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let (revision, cfg) = this.core.config_snapshot();
    if cfg.proxy_ports.len() >= MAX_PROXY_PORTS {
        return;
    }
    let Some(mut source) = cfg.proxy_ports.iter().find(|p| p.id == id).cloned() else {
        return;
    };
    source.id = crate::ui::fields::fresh_id("port");
    source.name = format!("{} (2)", source.name);
    source.enabled = false;
    source.listen_addr = super::super::model::suggest_address(&cfg, &source.listen_addr);
    let mut draft = super::super::model::Draft::new(Some(&source), revision, window, cx);
    draft.editing_id = None;
    this.ports.draft = Some(draft);
    this.page_scrolls.reset(crate::ui::NavTab::Ports);
    this.ports.error = None;
    this.ports.pending = None;
    this.success(tr::copied());
    cx.notify();
}

fn toggle(
    this: &mut ProxyFilterApp,
    id: &str,
    running: bool,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let (_, mut cfg) = this.core.config_snapshot();
    let Some(port) = cfg.proxy_ports.iter_mut().find(|p| p.id == id) else {
        return;
    };
    port.enabled = !running;
    if super::super::model::needs_nonloopback_confirmation(port) && !running {
        let ids = [id.to_owned()].into_iter().collect();
        this.ports.pending = Some(Pending::Start {
            ids,
            revision: this.core.config_revision(),
        });
        cx.notify();
        return;
    }
    let success = if port.enabled {
        tr::started()
    } else {
        tr::stopped_msg()
    };
    this.change_config(
        success,
        window,
        cx,
        move |c| c.proxy_ports = cfg.proxy_ports.clone(),
        |_, _, _, _| {},
    );
}
