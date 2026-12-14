//! 「Export current profile」 card: serialize the live configuration to
//! `exports/` or the clipboard. Format chips live on the current-profile card.
use crate::i18n::profiles as tr;
use crate::ui::{
    components::{card, section_header},
    fields::fresh_id,
    ProxyFiterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, IconName, Sizable,
};
use gpui_kit::*;
use proxyfiter_core::{export_config_string, export_config_to_dir};

pub(super) fn render(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Div {
    let fmt = app.export_format;
    let frame = app.frame();
    card(cx)
        .child(section_header(
            tr::export_profile(),
            tr::export_hint(),
            None,
            cx,
        ))
        .child(
            h_flex()
                .gap_2()
                .flex_wrap()
                .child(
                    Button::new("save-profile")
                        .primary()
                        .small()
                        .icon(IconName::FolderOpen)
                        .label(tr::export_file(fmt.extension().to_ascii_uppercase()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.allows(frame) {
                                return;
                            }
                            let folder = fresh_id("profile");
                            let target = this.core.data_dir.join("exports").join(&folder);
                            let result =
                                export_config_to_dir(&this.core.config.read(), target, fmt);
                            match result {
                                Ok(_) => {
                                    this.message(tr::saved(folder, fmt.default_filename()));
                                }
                                Err(err) => this.problem(&err),
                            }
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("copy-profile")
                        .small()
                        .outline()
                        .icon(IconName::Copy)
                        .label(tr::copy_profile())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.allows(frame) {
                                return;
                            }
                            let result = export_config_string(&this.core.config.read(), fmt);
                            this.copy_text(result, tr::copied(), cx);
                            cx.notify();
                        })),
                ),
        )
}
