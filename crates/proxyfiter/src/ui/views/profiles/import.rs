//! 「Import profile」 card: the clipboard preview stays review-only — the
//! reviewed candidate is applied (or saved as a profile) only after an
//! explicit confirm, never from a second clipboard read.
use super::summary;
use crate::i18n::profiles as tr;
use crate::i18n::{
    common,
    profiles::diff::{import_diff, DiffBase},
};
use crate::ui::views::profiles::{model, ops};
use crate::ui::{
    components::{card, hint, mono_box, section_header},
    fields::Field,
    Frame, ProxyFiterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::{exchange::import_routing_into, AppConfig, ExportFormat};

pub(super) fn render(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Div {
    let fmt = app.export_format;
    let frame = app.frame();
    let external = matches!(fmt, ExportFormat::ProxifierPpx | ExportFormat::ClashYaml);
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
    let mut card = card(cx).child(section_header(
        tr::import_profile(),
        tr::preview_hint(),
        Some(preview.into_any_element()),
        cx,
    ));
    card = card.when_some(app.pending_import.as_ref(), |page, candidate| {
        let base = DiffBase::of(&app.core.config.read());
        let lines = import_diff(&base, candidate, !external);
        page.child(mono_box(summary(candidate), "", cx))
            .children(lines.into_iter().map(|line| {
                hint(line.text, cx).text_color(if line.warn {
                    cx.theme().danger
                } else {
                    cx.theme().muted_foreground
                })
            }))
            .child(hint(
                if external {
                    tr::routing_hint()
                } else {
                    tr::replace_hint()
                },
                cx,
            ))
            .when(!external, |page| page.child(hint(tr::import_as_hint(), cx)))
            .child(
                v_flex().gap_1().child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(200.))
                                .child(app.import_name.render(tr::import_name_label(), cx)),
                        )
                        .child(import_as_button(frame, cx))
                        .child(replace_button(candidate, external, frame, cx))
                        .child(cancel_button(frame, cx)),
                ),
            )
    });
    card
}

fn import_as_button(frame: Frame, cx: &Context<ProxyFiterApp>) -> Button {
    Button::new("import-as-profile")
        .small()
        .primary()
        .label(tr::import_as())
        .tooltip(tr::import_as_tip())
        .on_click(cx.listener(move |this, _, window, cx| {
            if !this.allows(frame) {
                return;
            }
            let Some(candidate) = this.pending_import.clone() else {
                return;
            };
            let name = this.import_name.text(cx);
            let (taken, total) = this
                .profiles_cache
                .list()
                .map(|list| model::taken_names(list, None))
                .unwrap_or_default();
            if let Some(issue) = model::name_issue(&name, &taken, total, true) {
                this.error(crate::i18n::profiles::form::issue_text(issue));
            } else {
                let profile = candidate.routing_profile(&name);
                ops::import_named(this, &name, profile, window, cx);
            }
            cx.notify();
        }))
}

fn replace_button(
    candidate: &AppConfig,
    external: bool,
    frame: Frame,
    cx: &Context<ProxyFiterApp>,
) -> Button {
    let label = tr::confirmation(external, candidate);
    Button::new("confirm-import")
        .small()
        .danger()
        .label(label)
        .on_click(cx.listener(move |this, _, window, cx| {
            if this.allows(frame) {
                this.confirm_import(window, cx);
                cx.notify();
            }
        }))
}

fn cancel_button(frame: Frame, cx: &Context<ProxyFiterApp>) -> Button {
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
        }))
}

impl ProxyFiterApp {
    /// Invalidate the frame so a stale confirm button cannot authorize a newer
    /// preview, then clear the reviewed candidate.
    fn clear_review(&mut self) {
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
                // Default name for the optional "import as profile" action.
                let stamp = chrono::Local::now().format("%Y-%m-%d %H:%M");
                self.import_name.entity().update(cx, |state, cx| {
                    state.set_value(format!("{} {stamp}", tr::import_as()), window, cx);
                });
                self.message(tr::ready());
            }
            Err(err) => self.problem(&err),
        }
    }

    fn confirm_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let frame = self.frame();
        if !self.allows(frame) {
            return;
        }
        if self.drafts_pending(window, cx) {
            return self.error(tr::unsaved());
        }
        let Some(candidate) = self.pending_import.clone() else {
            return;
        };
        let addr = candidate.mixed_listen_addr.clone();
        self.apply_async(
            frame,
            candidate,
            tr::imported(),
            window,
            cx,
            move |app, ok, window, cx| {
                if ok {
                    app.listener = Field::new(addr, common::listener_placeholder, window, cx);
                    app.rule_page = 0;
                    app.node_page = 0;
                }
            },
        );
    }
}
