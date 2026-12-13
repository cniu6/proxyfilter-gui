//! Apply only the reviewed profile, without re-reading the clipboard.
use super::pac;
use crate::i18n::{common, profiles as tr};
use crate::ui::{
    components::{card, hint, mono_box, section_header},
    fields::{choice, fresh_id, Field},
    mode_label, Frame, ProxyFiterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, v_flex, IconName, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::{
    exchange::import_routing_into, export_config_string, export_config_to_dir, AppConfig,
    ExportFormat,
};

/// Render a summary only. Serialized credentials and raw imports never live in a banner.
pub(crate) fn render(app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> Div {
    let frame = app.frame();
    let current = summary(&app.core.config.read());
    let settings = card(cx)
        .child(section_header(
            tr::current_profile(),
            tr::formats(),
            None,
            cx,
        ))
        .child(mono_box(current, "", cx))
        .child(
            h_flex()
                .gap_2()
                .flex_wrap()
                .children(
                    tr::choices()
                        .into_iter()
                        .enumerate()
                        .map(|(i, (f, label))| {
                            choice(("format", i), label, app.export_format == f).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    if this.allows(frame) {
                                        this.export_format = f;
                                        this.clear_review();
                                        this.message(tr::selected(label));
                                        cx.notify();
                                    }
                                }),
                            )
                        }),
                ),
        );
    v_flex()
        .gap_3()
        .child(settings)
        .child(import_card(app, frame, cx))
        .child(export_card(app.export_format, frame, cx))
        .child(pac::render(app, cx))
}

fn summary(cfg: &AppConfig) -> Vec<String> {
    tr::summary(cfg, mode_label(cfg.active_engine))
}

fn import_card(app: &ProxyFiterApp, frame: Frame, cx: &Context<ProxyFiterApp>) -> Div {
    use ExportFormat::{ClashYaml, ProxifierPpx};
    let external = matches!(app.export_format, ProxifierPpx | ClashYaml);
    let preview = Button::new("import-preview")
        .small()
        .outline()
        .label(tr::preview())
        .on_click(cx.listener(move |this, _, window, cx| {
            if this.allows(frame) {
                this.preview_import(window, cx);
                cx.notify();
            }
        }));
    card(cx)
        .child(section_header(
            tr::import_profile(),
            tr::preview_hint(),
            Some(preview.into_any_element()),
            cx,
        ))
        .when_some(app.pending_import.as_ref(), |page, candidate| {
            page.child(mono_box(summary(candidate), "", cx))
                .child(hint(
                    if external {
                        tr::routing_hint()
                    } else {
                        tr::replace_hint()
                    },
                    cx,
                ))
                .child(
                    h_flex()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            Button::new("confirm-import")
                                .small()
                                .danger()
                                .label(tr::confirmation(external, candidate))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if this.allows(frame) {
                                        this.confirm_import(window, cx);
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            Button::new("cancel-import")
                                .small()
                                .outline()
                                .label(tr::cancel_import())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if this.allows(frame) {
                                        this.clear_review();
                                        this.message(tr::canceled());
                                        cx.notify();
                                    }
                                })),
                        ),
                )
        })
}

fn export_card(fmt: ExportFormat, frame: Frame, cx: &Context<ProxyFiterApp>) -> Div {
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
                                Ok(_) => this.message(tr::saved(folder, fmt.default_filename())),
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

impl ProxyFiterApp {
    fn clear_review(&mut self) {
        // An old confirm button must never authorize a newer clipboard preview.
        self.gate.invalidate();
        self.pending_import = None;
    }

    fn drafts_pending(&self, window: &mut Window, cx: &mut App) -> bool {
        self.node.is_some()
            || self.rule.is_some()
            || self
                .listener
                .checked_edit(window, cx)
                .is_none_or(|edit| edit.raw != self.core.config.read().mixed_listen_addr)
    }

    fn preview_import(&mut self, window: &mut Window, cx: &mut App) {
        self.clear_review();
        if self.drafts_pending(window, cx) {
            return self.error(tr::unsaved());
        }
        let Some(raw) = cx
            .read_from_clipboard()
            .and_then(|entry| entry.text())
            .filter(|s| !s.trim().is_empty())
        else {
            return self.error(tr::empty_clipboard());
        };
        let parsed = import_routing_into(&self.core.config.read(), &raw, self.export_format);
        match parsed {
            Ok(candidate) => {
                self.pending_import = Some(candidate);
                self.message(tr::ready());
            }
            Err(err) => self.problem(&err),
        }
    }

    fn confirm_import(&mut self, window: &mut Window, cx: &mut App) {
        if self.drafts_pending(window, cx) {
            return self.error(tr::unsaved());
        }
        let Some(candidate) = self.pending_import.clone() else {
            return;
        };
        let addr = candidate.mixed_listen_addr.clone();
        if self.apply(candidate, tr::imported()) {
            self.listener = Field::new(addr, common::listener_placeholder, window, cx);
            self.rule_page = 0;
            self.node_page = 0;
        }
    }

    pub(super) fn copy_text(
        &mut self,
        result: anyhow::Result<String>,
        success: &'static str,
        cx: &mut App,
    ) {
        match result {
            Ok(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.message(success);
            }
            Err(err) => self.problem(&err),
        }
    }
}
