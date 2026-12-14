//! 「Current profile」 card: sanitized summary (including the active profile)
//! plus the shared export-format chips that also drive import preview.
use super::{summary, FORMATS};
use crate::i18n::profiles as tr;
use crate::ui::{
    components::{card, mono_box, section_header},
    fields::choice,
    ProxyFiterApp,
};
use gpui_kit::component::h_flex;
use gpui_kit::*;

pub(super) fn render(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Div {
    let fmt = app.export_format;
    let frame = app.frame();
    let mut lines = {
        let cfg = app.core.config.read();
        summary(&cfg)
    };
    let active = model_label(app);
    lines.insert(1, tr::active_label(active));
    card(cx)
        .child(section_header(
            tr::current_profile(),
            tr::formats(),
            None,
            cx,
        ))
        .child(mono_box(lines, "", cx))
        .child(
            h_flex()
                .gap_2()
                .flex_wrap()
                .children(FORMATS.iter().enumerate().map(|(i, (f, label))| {
                    choice(("format", i), *label, fmt == *f, cx).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if this.allows(frame) {
                                this.export_format = *f;
                                // An old confirmation must never apply a preview
                                // prepared for a different format.
                                this.pending_import = None;
                                this.message(tr::selected(*label));
                                cx.notify();
                            }
                        },
                    ))
                })),
        )
}

/// Active profile label from the shared cache, without touching user names.
fn model_label(app: &ProxyFiterApp) -> String {
    let list = app.profiles_cache.list();
    match app.profiles_cache.active() {
        Some(id) => list
            .and_then(|infos| infos.iter().find(|info| info.id == id))
            .map(|info| {
                if info.name.is_empty() {
                    id.to_owned()
                } else {
                    info.name.clone()
                }
            })
            .unwrap_or_else(|| id.to_owned()),
        None => tr::unarchived_name().to_owned(),
    }
}
