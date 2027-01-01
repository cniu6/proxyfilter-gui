//! Shared copy/paste batch import-export modal and clipboard actions for both
//! the Rules and Proxies pages. Exports canonical TOML; imports strict TOML or
//! JSON with redacted count-only previews and atomic validation before apply.

use crate::i18n::{batch_io as tr, common};
use crate::problem::Problem;
use crate::ui::components::hint;
use crate::ui::fields::fresh_id;
use crate::ui::shell::overlay;
use crate::ui::tokens;
use crate::ui::widgets::prose::prose;
use crate::ui::widgets::resizable::{self, Spec};
use crate::ui::widgets::{control::ControlExt, segmented::segmented};
use crate::ui::{Confirm, NavTab, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    input::{Editor, EditorState, InputEvent},
    theme::ActiveTheme,
    v_flex, Disableable, Icon, IconName, Sizable, StyledExt,
};
use gpui_kit::*;
use proxyfilter_core::{
    apply_proxies_batch, apply_rules_batch, evaluation_order, export_proxies_batch,
    export_rules_batch, parse_proxies_batch, parse_rules_batch, summarize_proxies_batch,
    summarize_rules_batch, BatchImportMode, ProxiesBatchSummary, ProxyChain, ProxyGroup, ProxyNode,
    RulesBatchSummary, DEFAULT_RULE_ID,
};
use std::collections::HashSet;

pub(in crate::ui) mod files;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum BatchIoKind {
    Rules,
    Proxies,
}

#[derive(Debug, Clone)]
pub(in crate::ui) enum BatchCheck {
    Empty,
    RulesValid(RulesBatchSummary),
    ProxiesValid(ProxiesBatchSummary),
    Invalid(Problem),
}

pub(in crate::ui) struct BatchIoModal {
    pub kind: BatchIoKind,
    pub mode: BatchImportMode,
    pub editor: Entity<EditorState>,
    pub status: BatchCheck,
    _sub: Subscription,
}

fn validate_text(kind: BatchIoKind, raw: &str) -> BatchCheck {
    if raw.trim().is_empty() {
        return BatchCheck::Empty;
    }
    match kind {
        BatchIoKind::Rules => match parse_rules_batch(raw) {
            Ok(rules) => BatchCheck::RulesValid(summarize_rules_batch(&rules)),
            Err(err) => BatchCheck::Invalid(Problem::from_error(&err)),
        },
        BatchIoKind::Proxies => match parse_proxies_batch(raw) {
            Ok(batch) => BatchCheck::ProxiesValid(summarize_proxies_batch(&batch)),
            Err(err) => BatchCheck::Invalid(Problem::from_error(&err)),
        },
    }
}

pub(in crate::ui) fn open(
    app: &mut ProxyFilterApp,
    kind: BatchIoKind,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let editor = cx.new(|cx| EditorState::new(window, cx).language("toml"));
    let focus = editor.read(cx).focus_handle(cx);
    let sub = cx.subscribe(&editor, |this, _, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Change) {
            if let Some(modal) = &mut this.batch_io {
                let text = modal.editor.read(cx).value().to_string();
                modal.status = validate_text(modal.kind, &text);
            }
            cx.notify();
        }
    });
    app.batch_io = Some(BatchIoModal {
        kind,
        mode: BatchImportMode::Append,
        editor,
        status: BatchCheck::Empty,
        _sub: sub,
    });
    app.confirm = None;
    focus.focus(window, cx);
    cx.notify();
}

/// Request clipboard copy for the active page's rules or proxies, warning first
/// when static profile encryption is enabled.
pub(in crate::ui) fn request_copy(
    app: &mut ProxyFilterApp,
    kind: BatchIoKind,
    cx: &mut Context<ProxyFilterApp>,
) {
    if app.core.is_encrypted() {
        app.confirm = Some(Confirm::CopyPlaintextBatch(kind));
        cx.notify();
        return;
    }
    copy_now(app, kind, cx);
}

/// Export selected items (or all visible/configured items when none selected)
/// directly to the system clipboard as canonical TOML.
pub(in crate::ui) fn copy_now(
    app: &mut ProxyFilterApp,
    kind: BatchIoKind,
    cx: &mut Context<ProxyFilterApp>,
) {
    if let Some((text, count)) = payload(app, kind, cx) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        app.success(match kind {
            BatchIoKind::Rules => tr::copied_rules(count),
            BatchIoKind::Proxies => tr::copied_proxies(count),
        });
    }
    cx.notify();
}

/// The same entries written to a file the user picks.
pub(in crate::ui) fn request_save(
    app: &mut ProxyFilterApp,
    kind: BatchIoKind,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    if app.core.is_encrypted() {
        app.confirm = Some(Confirm::SavePlaintextBatch(kind));
        cx.notify();
        return;
    }
    save_now(app, kind, window, cx);
}

pub(in crate::ui) fn save_now(
    app: &mut ProxyFilterApp,
    kind: BatchIoKind,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    if let Some((text, _)) = payload(app, kind, cx) {
        let name = match kind {
            BatchIoKind::Rules => "proxyfilter-rules.toml",
            BatchIoKind::Proxies => "proxyfilter-proxies.toml",
        };
        files::save(app, text, name, window, cx);
    }
    cx.notify();
}

/// The text and how many entries it holds; `None` once the reason is shown.
fn payload(
    app: &mut ProxyFilterApp,
    kind: BatchIoKind,
    cx: &mut Context<ProxyFilterApp>,
) -> Option<(String, usize)> {
    match kind {
        BatchIoKind::Rules => {
            let stale = app.rule_batch.revision_mismatch(app.core.config_revision());
            let selected = if stale {
                Vec::new()
            } else {
                app.rule_batch.selected_ids()
            };
            let rules = if !selected.is_empty() {
                let chosen: HashSet<&str> = selected.iter().map(String::as_str).collect();
                let cfg = app.core.config.read();
                evaluation_order(&cfg.rules)
                    .into_iter()
                    .filter_map(|idx| cfg.rules.get(idx))
                    .filter(|r| r.id != DEFAULT_RULE_ID && chosen.contains(r.id.as_str()))
                    .cloned()
                    .collect::<Vec<_>>()
            } else {
                let visible = super::rules::visible_rule_rows(app, cx);
                let visible_ids: HashSet<String> = visible
                    .into_iter()
                    .filter(|r| !r.is_default)
                    .map(|r| r.id)
                    .collect();
                let cfg = app.core.config.read();
                evaluation_order(&cfg.rules)
                    .into_iter()
                    .filter_map(|idx| cfg.rules.get(idx))
                    .filter(|r| visible_ids.contains(&r.id))
                    .cloned()
                    .collect::<Vec<_>>()
            };
            if rules.is_empty() {
                app.error(tr::nothing_to_copy());
                return None;
            }
            let count = rules.len();
            match export_rules_batch(&rules) {
                Ok(text) => Some((text, count)),
                Err(err) => {
                    app.problem(&err);
                    None
                }
            }
        }
        BatchIoKind::Proxies => {
            let (nodes, groups, chains) = {
                let cfg = app.core.config.read();
                let stale = app.node_batch.revision_mismatch(app.core.config_revision());
                let selected = if stale {
                    Vec::new()
                } else {
                    app.node_batch.selected_ids()
                };
                collect_proxies(&cfg, &selected)
            };
            let total = nodes.len() + groups.len() + chains.len();
            if total == 0 {
                app.error(tr::nothing_to_copy());
                return None;
            }
            match export_proxies_batch(&nodes, &groups, &chains) {
                Ok(text) => Some((text, total)),
                Err(err) => {
                    app.problem(&err);
                    None
                }
            }
        }
    }
}

/// Include transitive members/hops of selected groups and chains so pasted
/// selections remain self-contained and pass validation.
fn collect_proxies(
    cfg: &proxyfilter_core::AppConfig,
    selected: &[String],
) -> (Vec<ProxyNode>, Vec<ProxyGroup>, Vec<ProxyChain>) {
    if selected.is_empty() {
        return (
            cfg.proxies.clone(),
            cfg.proxy_groups.clone(),
            cfg.proxy_chains.clone(),
        );
    }
    let mut keep: HashSet<String> = selected.iter().cloned().collect();
    let mut todo: Vec<String> = selected.to_vec();
    while let Some(id) = todo.pop() {
        if let Some(group) = cfg.proxy_groups.iter().find(|g| g.id == id) {
            for m in &group.members {
                if keep.insert(m.clone()) {
                    todo.push(m.clone());
                }
            }
        } else if let Some(chain) = cfg.proxy_chains.iter().find(|c| c.id == id) {
            for hop in &chain.hops {
                if keep.insert(hop.clone()) {
                    todo.push(hop.clone());
                }
            }
        }
    }
    (
        cfg.proxies
            .iter()
            .filter(|n| keep.contains(&n.id))
            .cloned()
            .collect(),
        cfg.proxy_groups
            .iter()
            .filter(|g| keep.contains(&g.id))
            .cloned()
            .collect(),
        cfg.proxy_chains
            .iter()
            .filter(|c| keep.contains(&c.id))
            .cloned()
            .collect(),
    )
}

fn apply_import(app: &mut ProxyFilterApp, window: &mut Window, cx: &mut Context<ProxyFilterApp>) {
    let Some(modal) = &app.batch_io else {
        return;
    };
    let kind = modal.kind;
    let mode = modal.mode;
    let editor_id = modal.editor.entity_id();
    let raw = modal.editor.read(cx).value().to_string();
    let expected_tab = match kind {
        BatchIoKind::Rules => NavTab::Rules,
        BatchIoKind::Proxies => NavTab::Proxies,
    };
    if app.active_tab != expected_tab {
        return;
    }
    let frame = app.frame();
    if !app.allows(frame) {
        return;
    }
    let mut candidate = app.core.config.read().clone();
    let count = match kind {
        BatchIoKind::Rules => match parse_rules_batch(&raw)
            .and_then(|rules| apply_rules_batch(&mut candidate, rules, mode, fresh_id))
        {
            Ok(n) => n,
            Err(err) => {
                if let Some(m) = &mut app.batch_io {
                    m.status = BatchCheck::Invalid(Problem::from_error(&err));
                }
                cx.notify();
                return;
            }
        },
        BatchIoKind::Proxies => match parse_proxies_batch(&raw)
            .and_then(|batch| apply_proxies_batch(&mut candidate, batch, mode, fresh_id))
        {
            Ok(n) => n,
            Err(err) => {
                if let Some(m) = &mut app.batch_io {
                    m.status = BatchCheck::Invalid(Problem::from_error(&err));
                }
                cx.notify();
                return;
            }
        },
    };
    let msg = match kind {
        BatchIoKind::Rules => tr::imported_rules(count),
        BatchIoKind::Proxies => tr::imported_proxies(count),
    };
    app.apply_async(frame, candidate, "", window, cx, move |app, ok, cx| {
        if ok {
            if app
                .batch_io
                .as_ref()
                .is_some_and(|m| m.editor.entity_id() == editor_id)
            {
                app.batch_io = None;
            }
            app.rule_batch.clear();
            app.node_batch.clear();
            app.sync_rule_selection(cx);
            if app.gate.same_visit(frame) {
                app.success(msg);
            }
        }
    });
}

/// Ctrl+V on the rules list: append the copied rules without the dialog.
/// They rank below the existing rules and above a trailing Default rule.
pub(in crate::ui) fn paste_rules(
    app: &mut ProxyFilterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    crate::ui::clipboard::paste(app, window, cx, |app, text, window, cx| {
        // A browser answers later, when the page or an editor may have changed.
        if app.active_tab != NavTab::Rules || app.rule.is_some() {
            return;
        }
        let Some(raw) = text.filter(|s| !s.trim().is_empty()) else {
            app.error(tr::clipboard_empty());
            cx.notify();
            return;
        };
        let Ok(rules) = parse_rules_batch(&raw) else {
            app.error(tr::not_rules());
            cx.notify();
            return;
        };
        let frame = app.frame();
        if !app.allows(frame) {
            return;
        }
        let mut candidate = app.core.config.read().clone();
        let known: HashSet<String> = candidate.rules.iter().map(|r| r.id.clone()).collect();
        let count =
            match apply_rules_batch(&mut candidate, rules, BatchImportMode::Append, fresh_id) {
                Ok(count) => count,
                Err(err) => {
                    app.problem(&err);
                    cx.notify();
                    return;
                }
            };
        let first = candidate
            .rules
            .iter()
            .find(|r| !known.contains(&r.id))
            .map(|r| r.id.clone());
        app.apply_async(frame, candidate, "", window, cx, move |app, ok, cx| {
            if ok {
                app.rule_batch.clear();
                app.sync_rule_selection(cx);
                if let Some(id) = &first {
                    app.reveal_saved_rule(id, cx);
                }
                if app.gate.same_visit(frame) {
                    app.success(tr::imported_rules(count));
                }
            }
        });
        cx.notify();
    });
}

const SPEC: Spec = Spec {
    key: "batch_io",
    width: 680.,
    height: Some(480.),
    share: (0.55, 0.7),
    most: (1100., 840.),
    least: (460., 360.),
};

pub(crate) fn render(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Option<Stateful<Div>> {
    let modal = app.batch_io.as_ref()?;
    let theme = cx.theme().clone();
    let title = match modal.kind {
        BatchIoKind::Rules => tr::title_rules(),
        BatchIoKind::Proxies => tr::title_proxies(),
    };
    let valid = matches!(
        modal.status,
        BatchCheck::RulesValid(_) | BatchCheck::ProxiesValid(_)
    );
    let status_line = match &modal.status {
        BatchCheck::Empty => hint(tr::paste_hint(), cx),
        BatchCheck::RulesValid(s) => h_flex()
            .items_center()
            .gap_1p5()
            .text_size(tokens::CAPTION)
            .text_color(theme.success)
            .child(Icon::new(IconName::Check).with_size(px(14.)))
            .child(prose(tr::summary_rules(s.rules, s.groups, s.tags))),
        BatchCheck::ProxiesValid(s) => h_flex()
            .items_center()
            .gap_1p5()
            .text_size(tokens::CAPTION)
            .text_color(theme.success)
            .child(Icon::new(IconName::Check).with_size(px(14.)))
            .child(prose(tr::summary_proxies(s.nodes, s.groups, s.chains))),
        BatchCheck::Invalid(problem) => h_flex()
            .items_center()
            .gap_1p5()
            .text_size(tokens::CAPTION)
            .text_color(theme.danger)
            .child(Icon::new(IconName::CircleAlert).with_size(px(14.)))
            .child(div().flex_1().min_w_0().truncate().child(problem.text())),
    };

    let controls = h_flex()
        .items_center()
        .justify_between()
        .gap_2()
        .flex_wrap()
        .child(
            h_flex()
                .items_center()
                .gap_1p5()
                .child(
                    Button::new("batch-io-paste")
                        .icon(AssetIcon::ClipboardPaste)
                        .text_label(tr::paste_clipboard())
                        .on_click(cx.listener(|this, _, window, cx| {
                            crate::ui::clipboard::paste(
                                this,
                                window,
                                cx,
                                |this, text, window, cx| {
                                    let Some(raw) = text.filter(|s| !s.trim().is_empty()) else {
                                        this.error(tr::clipboard_empty());
                                        cx.notify();
                                        return;
                                    };
                                    if let Some(m) = &mut this.batch_io {
                                        m.editor.update(cx, |ed, cx| {
                                            ed.replace_all(raw.clone(), window, cx)
                                        });
                                        m.status = validate_text(m.kind, &raw);
                                    }
                                    cx.notify();
                                },
                            );
                        })),
                )
                .child(
                    Button::new("batch-io-file")
                        .icon(IconName::FolderOpen)
                        .text_label(crate::i18n::profiles::open_file())
                        .on_click(cx.listener(|this, _, window, cx| {
                            files::open_into_editor(this, window, cx);
                        })),
                )
                .child(
                    Button::new("batch-io-clear")
                        .text_label(tr::clear())
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(m) = &mut this.batch_io {
                                m.editor
                                    .update(cx, |ed, cx| ed.replace_all(String::new(), window, cx));
                                m.status = BatchCheck::Empty;
                            }
                            cx.notify();
                        })),
                ),
        )
        .child(segmented(
            "batch-io-mode",
            &[
                (BatchImportMode::Append, tr::mode_append()),
                (BatchImportMode::Replace, tr::mode_replace()),
            ],
            modal.mode,
            |this, mode, _, _| {
                if let Some(m) = &mut this.batch_io {
                    m.mode = mode;
                }
            },
            cx,
        ));

    let card = v_flex()
        .id("batch-io-card")
        .rounded(tokens::CARD_RADIUS)
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border)
        .shadow_xl()
        .p_4()
        .gap_3()
        .on_mouse_down(MouseButton::Left, overlay::keep_focus(cx))
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(div().text_size(tokens::BODY).font_semibold().child(title))
                .child(
                    Button::new("batch-io-close")
                        .ghost()
                        .icon(IconName::Close)
                        .accessibility_label(common::close())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.request_close_batch_io(cx);
                        })),
                ),
        )
        .child(controls)
        .child(
            div()
                .flex_1()
                .min_h(px(120.))
                .w_full()
                .rounded(tokens::ROW_RADIUS)
                .border_1()
                .border_color(theme.border)
                .overflow_hidden()
                .child(Editor::new(&modal.editor).h(relative(1.)).w_full().small()),
        )
        .child(
            div()
                .px_2p5()
                .py_1p5()
                .rounded(tokens::ROW_RADIUS)
                .bg(theme.secondary)
                .border_1()
                .border_color(theme.border)
                .child(status_line),
        )
        .child(
            h_flex()
                .items_center()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("batch-io-cancel")
                        .text_label(common::cancel())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.request_close_batch_io(cx);
                        })),
                )
                .child(
                    Button::new("batch-io-apply")
                        .primary()
                        .text_label(tr::apply())
                        .disabled(!valid)
                        .on_click(cx.listener(|this, _, window, cx| {
                            apply_import(this, window, cx);
                        })),
                ),
        );

    let card = resizable::dialog(app, SPEC, card, cx);
    Some(
        div()
            .id("batch-io-backdrop")
            .role(Role::Dialog)
            .aria_label(title)
            .occlude()
            .absolute()
            .inset_0()
            .bg(black().opacity(0.45))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                // A stray click outside must not throw pasted text away.
                cx.listener(|this, _, _, cx| {
                    if this
                        .batch_io
                        .as_ref()
                        .is_some_and(|modal| modal.editor.read(cx).value().trim().is_empty())
                    {
                        this.batch_io = None;
                        cx.notify();
                    }
                }),
            )
            .child(card),
    )
}
