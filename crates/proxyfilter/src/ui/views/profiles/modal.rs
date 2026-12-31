//! Unified Config & Profile Manager Modal triggered directly from the Rules page.
//! Standardizes on one future-proof extensible `.toml` storage format while importing
//! external `.json`, `.yaml`, and `.ppx` files cleanly into canonical TOML for editing.
use super::{
    file_dialog,
    model::{self, FormKind, ProfileRow, RowKind},
    name_form, ops,
};
use crate::i18n::{common, profiles as tr};
use crate::problem::Problem;
use crate::ui::components::hint;
use crate::ui::shell::overlay;
use crate::ui::widgets::prose::prose;
use crate::ui::widgets::resizable::{self, Spec};
use crate::ui::widgets::{
    control::{refresh_button, ControlExt},
    reorder,
};
use crate::ui::{palette, tokens, Confirm, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::base::ElementExt;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    input::{Editor, EditorState, InputEvent},
    scroll::ScrollableElement,
    theme::ActiveTheme,
    tooltip::Tooltip,
    v_flex, Disableable, Icon, IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::config::MAX_PROFILE_BYTES;
use proxyfilter_core::{
    decode_profile_toml, encode_profile_toml, import_profile_from_str,
    profiles::toml_error_location, ExportFormat, ProfileInfo, RoutingProfile,
};
use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::ui) enum ModalTarget {
    LiveRouting,
    SavedProfile { id: String, name: String },
}

#[derive(Debug, Clone)]
pub(in crate::ui) enum TomlInvalid {
    TooLarge,
    ParseAt(usize, usize),
    Problem(Problem),
}

impl TomlInvalid {
    fn message(&self) -> String {
        match self {
            Self::TooLarge => tr::file_too_large().to_owned(),
            Self::ParseAt(line, col) => tr::parse_error_at(*line, *col),
            Self::Problem(problem) => problem.to_string(),
        }
    }
}

#[derive(Debug, Clone)]
pub(in crate::ui) enum TomlCheck {
    Valid {
        nodes: usize,
        groups: usize,
        rules: usize,
        canonical: String,
    },
    Invalid(TomlInvalid),
}

impl TomlCheck {
    #[cfg(test)]
    fn invalid_text(&self) -> Option<String> {
        match self {
            Self::Valid { .. } => None,
            Self::Invalid(reason) => Some(reason.message()),
        }
    }
}

pub(in crate::ui) struct ProfileModalState {
    pub target: ModalTarget,
    pub editor: Entity<EditorState>,
    pub dirty: bool,
    pub busy: bool,
    pub check: TomlCheck,
    /// What the last foreign import could not carry over exactly.
    pub import_notes: Vec<proxyfilter_core::ImportNote>,
    card_width: Rc<Cell<Pixels>>,
    _sub: Subscription,
}

impl ProfileModalState {
    pub(in crate::ui) fn open(
        app: &mut ProxyFilterApp,
        window: &mut Window,
        cx: &mut Context<ProxyFilterApp>,
    ) {
        let initial_target = if let Some(active_id) = app.core.active_profile() {
            let title = app
                .profiles_cache
                .list()
                .and_then(|list| list.iter().find(|p| p.id == active_id))
                .map(|info| info.name.clone())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| active_id.clone());
            ModalTarget::SavedProfile {
                id: active_id,
                name: title,
            }
        } else {
            ModalTarget::LiveRouting
        };
        let target_id = match &initial_target {
            ModalTarget::LiveRouting => None,
            ModalTarget::SavedProfile { id, .. } => Some(id.as_str()),
        };
        let raw = match app.core.read_profile_toml(target_id) {
            Ok(raw) => raw,
            Err(err) => {
                app.problem(&err);
                return;
            }
        };
        let editor = cx.new(|cx| {
            let mut state = EditorState::new(window, cx).language("toml");
            state.set_value(raw.clone(), window, cx);
            state
        });
        let sub = cx.subscribe(&editor, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(modal) = &mut this.profile_modal {
                    modal.dirty = true;
                    let text = modal.editor.read(cx).value().to_string();
                    modal.check = check_toml(&text);
                }
                cx.notify();
            }
        });
        let check = check_toml(&raw);
        let focus = editor.read(cx).focus_handle(cx);
        app.profile_modal = Some(Self {
            target: initial_target,
            editor,
            dirty: false,
            busy: false,
            check,
            import_notes: Vec::new(),
            card_width: Rc::new(Cell::new(px(236.))),
            _sub: sub,
        });
        focus.focus(window, cx);
        ops::refresh(app, cx);
    }

    pub(in crate::ui) fn load_text(
        &mut self,
        target: ModalTarget,
        raw: String,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.target = target;
        self.dirty = false;
        self.import_notes.clear();
        self.check = check_toml(&raw);
        self.editor
            .update(cx, |ed, cx| ed.set_value(raw, window, cx));
    }
}

fn check_toml(raw: &str) -> TomlCheck {
    if raw.len() > MAX_PROFILE_BYTES {
        return TomlCheck::Invalid(TomlInvalid::TooLarge);
    }
    if let Ok(parsed) = decode_profile_toml(raw) {
        let canonical = encode_profile_toml(&parsed).unwrap_or_else(|_| raw.to_owned());
        return TomlCheck::Valid {
            nodes: parsed.proxies.len(),
            groups: parsed.proxy_groups.len(),
            rules: parsed.rules.len(),
            canonical,
        };
    }
    // Also accept canonical full AppConfig TOML cleanly and convert to RoutingProfile.
    if let Ok(imported) = import_profile_from_str(raw, ExportFormat::Toml, "Config") {
        let canonical = encode_profile_toml(&imported.profile).unwrap_or_else(|_| raw.to_owned());
        return TomlCheck::Valid {
            nodes: imported.profile.proxies.len(),
            groups: imported.profile.proxy_groups.len(),
            rules: imported.profile.rules.len(),
            canonical,
        };
    }
    if let Some((line, col)) = toml_error_location(raw) {
        return TomlCheck::Invalid(TomlInvalid::ParseAt(line, col));
    }
    match decode_profile_toml(raw) {
        Err(err) => TomlCheck::Invalid(TomlInvalid::Problem(Problem::from_error(&err))),
        Ok(_) => unreachable!(),
    }
}

fn detect_import_format(path: &Path, raw: &str) -> ExportFormat {
    match path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("json") => ExportFormat::Json,
        Some("yaml" | "yml") => ExportFormat::ClashYaml,
        Some("ppx") => ExportFormat::ProxifierPpx,
        Some("toml") => ExportFormat::Toml,
        _ => sniff_clipboard_format(raw),
    }
}

fn sniff_clipboard_format(raw: &str) -> ExportFormat {
    let trimmed = raw.trim_start();
    if trimmed.starts_with('{') {
        ExportFormat::Json
    } else if trimmed.starts_with('<') && trimmed.contains("ProxifierProfile") {
        ExportFormat::ProxifierPpx
    } else if trimmed.contains("rules:") && !trimmed.contains("[[rules]]") {
        ExportFormat::ClashYaml
    } else {
        ExportFormat::Toml
    }
}

fn import_any_to_toml(
    raw: &str,
    fmt_hint: Option<ExportFormat>,
    name_hint: &str,
) -> anyhow::Result<(String, Vec<proxyfilter_core::ImportNote>)> {
    if fmt_hint.is_none_or(|f| f == ExportFormat::Toml) {
        if let Ok(p) = decode_profile_toml(raw) {
            return Ok((encode_profile_toml(&p)?, Vec::new()));
        }
    }
    let fmt = fmt_hint.unwrap_or_else(|| sniff_clipboard_format(raw));
    let imported = import_profile_from_str(raw, fmt, name_hint)?;
    Ok((encode_profile_toml(&imported.profile)?, imported.notes))
}

const SPEC: Spec = Spec {
    key: "profiles",
    width: 980.,
    height: Some(640.),
    share: (0.75, 0.82),
    most: (1500., 960.),
    least: (640., 420.),
};

pub(crate) fn render(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Option<Stateful<Div>> {
    let modal = app.profile_modal.as_ref()?;
    let theme = cx.theme().clone();
    let list: Vec<ProfileInfo> = app
        .profiles_cache
        .list()
        .map(<[ProfileInfo]>::to_vec)
        .unwrap_or_default();
    let active = app.profiles_cache.active();
    let rows = model::rows_ordered(&list, active, &app.profile_order);

    let header = h_flex()
        .items_center()
        .justify_between()
        .gap_3()
        .px_4()
        .py_3()
        .border_b_1()
        .border_color(theme.border)
        .child(
            h_flex()
                .items_center()
                .gap_2p5()
                .child(
                    Icon::new(AssetIcon::Layers)
                        .with_size(px(18.))
                        .text_color(theme.primary),
                )
                .child(
                    div()
                        .text_size(tokens::BODY)
                        .font_semibold()
                        .child(tr::modal_title()),
                ),
        )
        .child(
            Button::new("profile-modal-close")
                .ghost()
                .icon(IconName::Close)
                .accessibility_label(common::close())
                .tooltip(common::close())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.request_close_profile_modal(cx);
                })),
        );

    let left_pane = render_left_pane(app, modal, &rows, cx);
    let right_pane = render_right_pane(app, modal, cx);

    let dialog = v_flex()
        .id("profile-manager-dialog")
        .rounded(tokens::CARD_RADIUS)
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, overlay::keep_focus(cx))
        .child(header)
        .child(
            h_flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(left_pane)
                .child(right_pane),
        );

    let dialog = resizable::dialog(app, SPEC, dialog, cx);
    Some(
        div()
            .id("profile-manager-backdrop")
            .role(Role::Dialog)
            .aria_label(tr::modal_title())
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .p_6()
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(0., 0., 0., 0.52))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.request_close_profile_modal(cx);
                }),
            )
            .child(dialog),
    )
}

fn badge_pill(text: impl Into<SharedString>, color: Hsla, dark: bool) -> Div {
    div()
        .flex_shrink_0()
        .px_2()
        .py_0p5()
        .rounded(px(4.))
        .bg(palette::status_tint(color, dark))
        .text_color(color)
        .text_size(tokens::BADGE_TEXT)
        .font_medium()
        .child(text.into())
}

fn render_left_pane(
    app: &ProxyFilterApp,
    modal: &ProfileModalState,
    rows: &[ProfileRow],
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let theme = cx.theme();
    let is_live = modal.target == ModalTarget::LiveRouting;
    let unarchived = app.profiles_cache.list().is_some() && app.profiles_cache.active().is_none();
    // Write-through keeps the active profile in step with the live config, so
    // say which one this card is; otherwise it reads like a fixed default.
    let follows = app.profiles_cache.active().and_then(|id| {
        app.profiles_cache
            .list()?
            .iter()
            .find(|p| p.id == id && !p.name.is_empty())
            .map(|p| tr::live_follows(&p.name))
    });

    let top_actions = h_flex()
        .gap_1()
        .flex_wrap()
        .child(
            Button::new("modal-new-blank")
                .icon(IconName::Plus)
                .text_label(tr::new_blank())
                .on_click(cx.listener(|this, _, window, cx| {
                    ops::open_form(this, FormKind::NewBlank, "", window, cx);
                    cx.notify();
                })),
        )
        .child(
            Button::new("modal-save-current")
                .text_label(tr::save_as())
                .on_click(cx.listener(|this, _, window, cx| {
                    ops::open_form(this, FormKind::SaveCurrent, "", window, cx);
                    cx.notify();
                })),
        )
        .child(refresh_button(
            "modal-refresh-list-spin",
            Button::new("modal-refresh-list")
                .ghost()
                .icon(AssetIcon::RefreshCw)
                .accessibility_label(tr::refresh())
                .tooltip(tr::refresh()),
            cx.listener(|this, _, _, cx| {
                if !this.profiles_cache.loading() {
                    ops::refresh(this, cx);
                }
                cx.notify();
            }),
            AssetIcon::RefreshCw,
            app.profiles_cache.loading(),
            cx,
        ));

    let live_summary = {
        let cfg = app.core.config.read();
        model::live_summary(&cfg)
    };
    let live_card = v_flex()
        .id("modal-target-live")
        .role(Role::Button)
        .aria_label(tr::default_config())
        .aria_selected(is_live)
        .tab_index(0)
        .focus_visible(|s| s.border_2().border_color(theme.primary))
        .p_2p5()
        .gap_1()
        .rounded(tokens::SUBCARD_RADIUS)
        .border_1()
        .border_color(if is_live { theme.primary } else { theme.border })
        .bg(if is_live {
            theme.primary.opacity(0.08)
        } else {
            theme.secondary
        })
        .cursor_pointer()
        .on_click(cx.listener(|this, _, window, cx| {
            let Some(m) = &this.profile_modal else {
                return;
            };
            if m.busy {
                return;
            }
            if m.target == ModalTarget::LiveRouting && m.dirty {
                return;
            }
            if m.dirty {
                this.confirm = Some(Confirm::DiscardProfile(Some(ModalTarget::LiveRouting)));
                cx.notify();
                return;
            }
            match this.core.read_profile_toml(None) {
                Ok(raw) => {
                    if let Some(modal) = &mut this.profile_modal {
                        modal.load_text(ModalTarget::LiveRouting, raw, window, cx);
                    }
                }
                Err(err) => this.problem(&err),
            }
            cx.notify();
        }))
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .gap_1()
                .child(
                    div()
                        .text_size(tokens::BODY)
                        .font_semibold()
                        .child(tr::default_config()),
                )
                .when(unarchived, |line| {
                    line.child(badge_pill(
                        tr::current_badge(),
                        theme.success,
                        theme.is_dark(),
                    ))
                }),
        )
        .child(hint(live_summary, cx))
        .when_some(follows, |card, text| card.child(hint(text, cx)));

    let left_w = if app.compact { px(228.) } else { px(320.) };
    v_flex()
        .w(left_w)
        .h_full()
        .flex_shrink_0()
        .border_r_1()
        .border_color(theme.border)
        .p_3()
        .gap_2()
        .child(top_actions)
        .when(
            matches!(
                app.profile_form.as_ref().map(|f| &f.kind),
                Some(FormKind::NewBlank | FormKind::SaveCurrent)
            ),
            |col| col.children(name_form(app, cx)),
        )
        .child(live_card)
        .child(
            v_flex()
                .id("modal-profiles-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .gap_1p5()
                .on_prepaint({
                    let width = modal.card_width.clone();
                    move |bounds, _, _| width.set(bounds.size.width)
                })
                .children(
                    rows.iter()
                        .enumerate()
                        .map(|(i, row)| profile_list_row(app, modal, row, i, cx)),
                ),
        )
}

#[derive(Clone)]
struct DragProfile {
    id: String,
    title: String,
    summary: Option<String>,
    active: bool,
    width: Pixels,
    index: usize,
}

struct DraggedProfileView(DragProfile);

impl Render for DraggedProfileView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let width = if self.0.width > px(120.) {
            self.0.width
        } else {
            px(236.)
        };
        let body = v_flex()
            .w(width)
            .p_2()
            .gap_0p5()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_1p5()
                    .child(reorder::grip(cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(tokens::BODY)
                            .font_medium()
                            .text_color(theme.foreground)
                            .child(self.0.title.clone()),
                    )
                    .when(self.0.active, |r| {
                        r.child(badge_pill(
                            tr::current_badge(),
                            theme.success,
                            theme.is_dark(),
                        ))
                    }),
            )
            .when_some(self.0.summary.clone(), |col, s| col.child(hint(s, cx)));
        reorder::preview_frame(cx).child(body)
    }
}

impl ProxyFilterApp {
    fn reorder_profile_list(
        &mut self,
        from_id: &str,
        to_id: &str,
        top: bool,
        cx: &mut Context<Self>,
    ) {
        if (from_id == to_id && !top) || from_id.is_empty() || to_id.is_empty() {
            return;
        }
        let Some(list) = self.profiles_cache.list() else {
            return;
        };
        let mut ids: Vec<String> = model::rows_ordered(list, None, &self.profile_order)
            .into_iter()
            .filter(|r| r.kind != RowKind::Overflow && !r.id.is_empty())
            .map(|r| r.id)
            .collect();
        let Some(from_idx) = ids.iter().position(|id| id == from_id) else {
            return;
        };
        let Some(to_idx) = ids.iter().position(|id| id == to_id) else {
            return;
        };
        let gap = if top { 0 } else { to_idx + 1 };
        reorder::move_item(&mut ids, from_idx, reorder::landing(from_idx, gap));
        self.profile_order = ids;
        model::save_order(&self.core.data_dir, &self.profile_order);
        cx.notify();
    }
}

fn profile_list_row(
    app: &ProxyFilterApp,
    modal: &ProfileModalState,
    row: &ProfileRow,
    index: usize,
    cx: &Context<ProxyFilterApp>,
) -> AnyElement {
    if row.kind == RowKind::Overflow {
        return hint(row.error.clone().unwrap_or_else(|| row.title.clone()), cx).into_any_element();
    }
    let theme = cx.theme().clone();
    let selected = matches!(
        &modal.target,
        ModalTarget::SavedProfile { id, .. } if id == &row.id
    );
    let corrupt = row.kind == RowKind::Corrupt;
    let id = row.id.clone();
    let title = row.title.clone();
    let editing_name = matches!(
        app.profile_form.as_ref().map(|f| &f.kind),
        Some(FormKind::Rename(target) | FormKind::Copy(target)) if target == &row.id
    );

    let drag_payload = DragProfile {
        id: id.clone(),
        title: title.clone(),
        summary: row.summary.clone(),
        active: row.is_active,
        width: modal.card_width.get(),
        index,
    };
    let drop_target_id = id.clone();
    let top_target_id = id.clone();

    let mut card = v_flex()
        .id(("modal-prof-card", index))
        .p_2()
        .rounded(tokens::ROW_RADIUS)
        .border_1()
        .border_color(if selected {
            theme.primary
        } else {
            theme.border
        })
        .bg(if selected {
            theme.primary.opacity(0.08)
        } else {
            theme.secondary
        })
        .gap_1()
        .on_drag(drag_payload, |drag, _, _, cx| {
            cx.new(|_| DraggedProfileView(drag.clone()))
        })
        .drag_over::<DragProfile>(move |style, dragged, _, cx| {
            reorder::drop_style(style, dragged.index, index, cx)
        })
        .on_drop::<DragProfile>(cx.listener(move |this, dragged: &DragProfile, _, cx| {
            this.reorder_profile_list(&dragged.id, &drop_target_id, false, cx);
        }));
    card = reorder::drop_zones::<DragProfile>(
        card,
        index == 0,
        move |dragged| (dragged.index != index).then_some(reorder::Line::Below),
        cx.listener(move |this, dragged: &DragProfile, _, cx| {
            this.reorder_profile_list(&dragged.id, &top_target_id, true, cx);
        }),
    );

    card = card.child(
        div()
            .id(("modal-prof-pick", index))
            .role(Role::Button)
            .aria_label(title.clone())
            .aria_selected(selected)
            .when(!corrupt, |el| {
                el.tab_index(0)
                    .focus_visible(|s| s.border_1().border_color(theme.primary))
            })
            .cursor_pointer()
            .on_click(cx.listener({
                let id = id.clone();
                let title = title.clone();
                move |this, _, window, cx| {
                    let Some(m) = &this.profile_modal else {
                        return;
                    };
                    if corrupt || m.busy {
                        return;
                    }
                    let next_target = ModalTarget::SavedProfile {
                        id: id.clone(),
                        name: title.clone(),
                    };
                    if m.target == next_target && m.dirty {
                        return;
                    }
                    if m.dirty {
                        this.confirm = Some(Confirm::DiscardProfile(Some(next_target)));
                        cx.notify();
                        return;
                    }
                    match this.core.read_profile_toml(Some(&id)) {
                        Ok(raw) => {
                            if let Some(m) = &mut this.profile_modal {
                                m.load_text(next_target, raw, window, cx);
                            }
                        }
                        Err(err) => this.problem(&err),
                    }
                    cx.notify();
                }
            }))
            .child(
                v_flex()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap_1p5()
                            .child(
                                div()
                                    .id(("modal-prof-grip", index))
                                    .flex_shrink_0()
                                    .cursor_grab()
                                    .on_click(|_, _, cx| cx.stop_propagation())
                                    .tooltip(|window, cx| {
                                        Tooltip::new(tr::drag_reorder_hint()).build(window, cx)
                                    })
                                    .child(reorder::grip(cx)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(tokens::BODY)
                                    .font_medium()
                                    .child(title.clone()),
                            )
                            .when(row.is_active, |r| {
                                r.child(badge_pill(
                                    tr::current_badge(),
                                    theme.success,
                                    theme.is_dark(),
                                ))
                            }),
                    )
                    .when_some(row.summary.clone(), |col, s| col.child(hint(s, cx)))
                    .when(corrupt, |col| {
                        col.child(
                            hint(
                                row.error
                                    .clone()
                                    .unwrap_or_else(|| tr::corrupt_fallback().to_owned()),
                                cx,
                            )
                            .text_color(theme.warning),
                        )
                    }),
            ),
    );

    let row_busy = modal.busy || app.profiles_pending;
    let mut ops_row = h_flex().gap_1().flex_wrap().items_center();
    if !corrupt {
        ops_row = ops_row
            .when(!row.is_active, |r| {
                let id = id.clone();
                r.child(
                    Button::new(("modal-switch", index))
                        .dense()
                        .primary()
                        .disabled(row_busy)
                        .text_label(tr::switch())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.profiles_pending
                                || this.profile_modal.as_ref().is_some_and(|m| m.busy)
                            {
                                return;
                            }
                            ops::switch_profile(this, &id, window, cx);
                        })),
                )
            })
            .child({
                let id = id.clone();
                let title = title.clone();
                Button::new(("modal-rename", index))
                    .dense()
                    .ghost()
                    .icon(AssetIcon::SquarePen)
                    .tooltip(tr::rename())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        ops::open_form(
                            this,
                            FormKind::Rename(id.clone()),
                            title.clone(),
                            window,
                            cx,
                        );
                        cx.notify();
                    }))
            })
            .child({
                let id = id.clone();
                let title = title.clone();
                Button::new(("modal-copy", index))
                    .dense()
                    .ghost()
                    .icon(IconName::Copy)
                    .tooltip(tr::copy())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let (taken, _) =
                            model::taken_names(this.profiles_cache.list().unwrap_or(&[]), None);
                        let def = model::copy_default(&title, &taken);
                        ops::open_form(this, FormKind::Copy(id.clone()), def, window, cx);
                        cx.notify();
                    }))
            });
    }
    if !row.is_active {
        let id = id.clone();
        ops_row = ops_row.child(
            Button::new(("modal-del", index))
                .dense()
                .ghost()
                .disabled(row_busy)
                .icon(AssetIcon::Trash)
                .tooltip(common::delete())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.profiles_pending || this.profile_modal.as_ref().is_some_and(|m| m.busy)
                    {
                        return;
                    }
                    this.confirm = Some(Confirm::DeleteProfile(id.clone()));
                    cx.notify();
                })),
        );
    }

    card = card.child(
        div()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(ops_row),
    );
    if editing_name {
        card = card.children(name_form(app, cx));
    }
    card.into_any_element()
}

fn render_right_pane(
    app: &ProxyFilterApp,
    modal: &ProfileModalState,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let theme = cx.theme().clone();
    let target_title = match &modal.target {
        ModalTarget::LiveRouting => tr::default_config().to_owned(),
        ModalTarget::SavedProfile { name, .. } => name.clone(),
    };
    let is_saved = matches!(modal.target, ModalTarget::SavedProfile { .. });
    let valid = matches!(modal.check, TomlCheck::Valid { .. });

    let tools = h_flex()
        .items_center()
        .justify_between()
        .gap_2()
        .flex_wrap()
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(tokens::BODY)
                        .font_semibold()
                        .child(target_title),
                )
                .when(modal.dirty, |row| {
                    row.child(badge_pill(
                        tr::unsaved_changes(),
                        theme.warning,
                        theme.is_dark(),
                    ))
                }),
        )
        .child(
            h_flex()
                .items_center()
                .gap_1()
                .flex_wrap()
                .child(
                    Button::new("modal-open-file")
                        .icon(IconName::FolderOpen)
                        .text_label(tr::open_file())
                        .disabled(modal.busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            open_file_into_editor(this, window, cx)
                        })),
                )
                .child(
                    Button::new("modal-paste-import")
                        .text_label(tr::paste_clipboard())
                        .disabled(modal.busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            crate::ui::clipboard::paste(
                                this,
                                window,
                                cx,
                                |this, text, window, cx| {
                                    let Some(raw) = text.filter(|s| !s.trim().is_empty()) else {
                                        this.error(tr::empty_clipboard());
                                        cx.notify();
                                        return;
                                    };
                                    match import_any_to_toml(&raw, None, "Clipboard") {
                                        Ok((toml_text, notes)) => {
                                            let report = !notes.is_empty();
                                            if let Some(m) = &mut this.profile_modal {
                                                m.editor.update(cx, |ed, cx| {
                                                    ed.replace_all(toml_text.clone(), window, cx)
                                                });
                                                m.dirty = true;
                                                m.check = check_toml(&toml_text);
                                                m.import_notes = notes;
                                            }
                                            if report {
                                                this.message(tr::ready_with_report());
                                            } else {
                                                this.message(tr::ready());
                                            }
                                        }
                                        Err(err) => this.problem(&err),
                                    }
                                    cx.notify();
                                },
                            );
                        })),
                )
                .child(
                    Button::new("modal-export-file")
                        .text_label(tr::save_file())
                        .disabled(modal.busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.core.is_encrypted() {
                                this.confirm = Some(Confirm::ExportPlaintextFile);
                                cx.notify();
                            } else {
                                save_editor_to_file(this, window, cx);
                            }
                        })),
                )
                .child(
                    Button::new("modal-copy-toml")
                        .icon(IconName::Copy)
                        .text_label(tr::copy())
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.core.is_encrypted() {
                                this.confirm = Some(Confirm::CopyPlaintextToml);
                                cx.notify();
                            } else if let Some(m) = &this.profile_modal {
                                let raw = m.editor.read(cx).value().to_string();
                                this.copy_text(Ok(raw), tr::copied(), cx);
                                cx.notify();
                            }
                        })),
                )
                .child(
                    Button::new("modal-format-toml")
                        .text_label(tr::format_toml())
                        .disabled(!valid)
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(m) = &mut this.profile_modal {
                                if let TomlCheck::Valid { canonical, .. } = &m.check {
                                    let text = canonical.clone();
                                    m.editor
                                        .update(cx, |ed, cx| ed.replace_all(text, window, cx));
                                }
                            }
                            cx.notify();
                        })),
                )
                .child(refresh_button(
                    "modal-reload-toml-spin",
                    Button::new("modal-reload-toml")
                        .ghost()
                        .icon(AssetIcon::RefreshCw)
                        .text_label(tr::reload_toml()),
                    cx.listener(|this, _, window, cx| {
                        let Some(m) = &this.profile_modal else {
                            return;
                        };
                        if m.busy {
                            return;
                        }
                        let t = m.target.clone();
                        if m.dirty {
                            this.confirm = Some(Confirm::DiscardProfile(Some(t)));
                            cx.notify();
                            return;
                        }
                        let id_opt = match &t {
                            ModalTarget::LiveRouting => None,
                            ModalTarget::SavedProfile { id, .. } => Some(id.as_str()),
                        };
                        match this.core.read_profile_toml(id_opt) {
                            Ok(raw) => {
                                if let Some(m) = &mut this.profile_modal {
                                    m.load_text(t, raw, window, cx);
                                }
                            }
                            Err(err) => this.problem(&err),
                        }
                        cx.notify();
                    }),
                    AssetIcon::RefreshCw,
                    modal.busy,
                    cx,
                )),
        );

    let status_line = match &modal.check {
        TomlCheck::Valid {
            nodes,
            groups,
            rules,
            ..
        } => h_flex()
            .items_center()
            .gap_2()
            .text_size(tokens::CAPTION)
            .text_color(theme.success)
            .child(Icon::new(IconName::Check).with_size(px(14.)))
            .child(prose(tr::valid_check(*nodes, *groups, *rules))),
        TomlCheck::Invalid(reason) => h_flex()
            .items_center()
            .gap_2()
            .text_size(tokens::CAPTION)
            .text_color(theme.danger)
            .child(Icon::new(IconName::CircleAlert).with_size(px(14.)))
            .child(div().flex_1().min_w_0().truncate().child(reason.message())),
    };

    let footer = h_flex()
        .items_center()
        .justify_between()
        .gap_2()
        .flex_wrap()
        .child(hint(tr::ext_convert_hint(), cx).min_w_0().max_w_full())
        .child(
            h_flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    Button::new("modal-create-from-toml")
                        .text_label(tr::save_as_new())
                        .disabled(!valid || modal.busy || app.profiles_pending)
                        .on_click(cx.listener(|this, _, _, cx| create_new_from_editor(this, cx))),
                )
                .when(is_saved, |row| {
                    row.child(
                        Button::new("modal-save-file-profile")
                            .text_label(tr::save_to_profile())
                            .disabled(!valid || modal.busy || app.profiles_pending)
                            .on_click(
                                cx.listener(|this, _, _, cx| save_editor_to_profile(this, cx)),
                            ),
                    )
                })
                .child(
                    Button::new("modal-apply-live")
                        .primary()
                        .text_label(tr::apply_live())
                        .disabled(!valid || modal.busy || app.profiles_pending)
                        .on_click(cx.listener(|this, _, _, cx| apply_editor_live(this, cx))),
                ),
        );

    v_flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .p_3()
        .gap_2()
        .child(tools)
        .child(
            div()
                .flex_1()
                // The dialog can be made small: the editor gives way first, so
                // the buttons under it stay on screen.
                .min_h(px(80.))
                .w_full()
                .on_mouse_down_out({
                    let ed = modal.editor.clone();
                    move |_, window, cx| {
                        if ed.read(cx).focus_handle(cx).is_focused(window) {
                            window.blur(cx);
                        }
                    }
                })
                .child(Editor::new(&modal.editor).h(relative(1.)).w_full().small()),
        )
        .child(
            div()
                .px_2p5()
                .py_1p5()
                .rounded(px(6.))
                .bg(theme.secondary)
                .border_1()
                .border_color(theme.border)
                .child(status_line),
        )
        .children(super::import_report::render(&modal.import_notes, cx))
        .child(footer)
}

fn open_file_into_editor(
    app: &mut ProxyFilterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let Some(m) = &mut app.profile_modal else {
        return;
    };
    if m.busy {
        return;
    }
    let editor = m.editor.entity_id();
    let target = m.target.clone();
    let before = m.editor.read(cx).value().to_string();
    m.busy = true;
    let window_handle = window.window_handle();
    let pick = file_dialog::prompt_open_file(tr::open_file(), file_dialog::owner_of(window), cx);
    cx.spawn(async move |weak, cx| {
        let res = match pick.await.into_path() {
            Ok(Some(path)) => {
                cx.background_executor()
                    .spawn(async move {
                        use std::io::Read;
                        let file = crate::core::open_file(&path)?;
                        let mut raw = String::new();
                        file.take(MAX_PROFILE_BYTES as u64 + 1)
                            .read_to_string(&mut raw)?;
                        if raw.len() > MAX_PROFILE_BYTES {
                            anyhow::bail!(Problem::new(tr::file_too_large, "PF5306"));
                        }
                        let fmt = detect_import_format(&path, &raw);
                        let stem = path
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or("Imported");
                        let canonical = import_any_to_toml(&raw, Some(fmt), stem)?;
                        Ok::<_, anyhow::Error>(Some((path, canonical)))
                    })
                    .await
            }
            Ok(None) => Ok(None),
            Err(err) => Err(err),
        };
        let mut pending_load = None;
        let _ = weak.update(cx, |app, cx| {
            let Some(m) = app
                .profile_modal
                .as_mut()
                .filter(|m| m.editor.entity_id() == editor)
            else {
                return;
            };
            m.busy = false;
            match res {
                Ok(Some((path, (toml_text, notes)))) => {
                    if m.target != target || m.editor.read(cx).value() != before {
                        app.message(tr::file_dialog_stale());
                    } else {
                        pending_load = Some((path, toml_text, notes));
                    }
                }
                Ok(None) => {}
                Err(err) => app.problem(&err),
            }
            cx.notify();
        });
        if let Some((path, toml_text, notes)) = pending_load {
            let _ = window_handle.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |app, cx| {
                    let Some(m) = app
                        .profile_modal
                        .as_mut()
                        .filter(|m| m.editor.entity_id() == editor)
                    else {
                        return;
                    };
                    if m.target != target || m.editor.read(cx).value() != before {
                        app.message(tr::file_dialog_stale());
                    } else {
                        m.check = check_toml(&toml_text);
                        m.editor
                            .update(cx, |ed, cx| ed.replace_all(toml_text, window, cx));
                        m.dirty = true;
                        m.import_notes = notes;
                        app.message(tr::imported_file(path.display()));
                    }
                    cx.notify();
                });
            });
        }
    })
    .detach();
    cx.notify();
}

pub(in crate::ui) fn save_editor_to_file(
    app: &mut ProxyFilterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let Some(m) = &mut app.profile_modal else {
        return;
    };
    if m.busy {
        return;
    }
    let raw = m.editor.read(cx).value().to_string();
    let content = match &m.check {
        TomlCheck::Valid { canonical, .. } => canonical.clone(),
        TomlCheck::Invalid(_) => raw,
    };
    let default_name = match &m.target {
        ModalTarget::LiveRouting => "proxyfilter-routing.toml".to_owned(),
        ModalTarget::SavedProfile { id, .. } => format!("{id}.toml"),
    };
    let editor = m.editor.entity_id();
    m.busy = true;
    let pick = file_dialog::prompt_save_toml_file(
        app.core.data_dir.clone(),
        default_name,
        file_dialog::owner_of(window),
        cx,
    );
    cx.spawn(async move |weak, cx| {
        let res = match pick.await.into_path() {
            Ok(Some(path)) => {
                cx.background_executor()
                    .spawn(async move {
                        crate::core::write_private(&path, content.as_bytes())?;
                        Ok::<_, anyhow::Error>(Some(path.display().to_string()))
                    })
                    .await
            }
            Ok(None) => Ok(None),
            Err(err) => Err(err),
        };
        let _ = weak.update(cx, |app, cx| {
            let Some(m) = app
                .profile_modal
                .as_mut()
                .filter(|m| m.editor.entity_id() == editor)
            else {
                return;
            };
            m.busy = false;
            match res {
                Ok(Some(path)) => app.message(tr::exported_file(path)),
                Ok(None) => {}
                Err(err) => app.problem(&err),
            }
            cx.notify();
        });
    })
    .detach();
    cx.notify();
}

fn save_editor_to_profile(app: &mut ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) {
    if app.profiles_pending || app.busy().is_some() {
        return;
    }
    let Some(m) = &mut app.profile_modal else {
        return;
    };
    if m.busy {
        return;
    }
    let ModalTarget::SavedProfile { id, .. } = &m.target else {
        return;
    };
    let id = id.clone();
    let editor_id = m.editor.entity_id();
    let expected_target = m.target.clone();
    let raw = m.editor.read(cx).value().to_string();
    let saved_raw = raw.clone();
    m.busy = true;
    app.profiles_pending = true;
    app.gate.invalidate();
    let core = app.core.clone();
    let task = cx
        .background_executor()
        .spawn(async move { core.save_profile_toml(&id, &raw) });
    cx.spawn(async move |weak, cx| {
        let res: anyhow::Result<RoutingProfile> = task.await;
        let _ = weak.update(cx, |app, cx| {
            app.profiles_pending = false;
            app.gate.invalidate();
            if let Some(m) = &mut app.profile_modal {
                m.busy = false;
                let same_buffer = m.editor.entity_id() == editor_id
                    && m.target == expected_target
                    && m.editor.read(cx).value().as_ref() == saved_raw;
                if res.is_ok() && same_buffer {
                    m.dirty = false;
                }
            }
            match res {
                Ok(profile) => {
                    ops::refresh(app, cx);
                    if let Some(m) = &mut app.profile_modal {
                        if m.editor.entity_id() == editor_id && m.target == expected_target {
                            if let ModalTarget::SavedProfile { name, .. } = &mut m.target {
                                *name = profile.name.clone();
                            }
                        }
                    }
                    app.message(tr::saved_profile_file(profile.name));
                }
                Err(err) => app.problem(&err),
            }
            cx.notify();
        });
    })
    .detach();
    cx.notify();
}

fn create_new_from_editor(app: &mut ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) {
    if app.profiles_pending || app.busy().is_some() {
        return;
    }
    let Some(m) = &mut app.profile_modal else {
        return;
    };
    if m.busy {
        return;
    }
    let editor_id = m.editor.entity_id();
    let expected_target = m.target.clone();
    let raw = m.editor.read(cx).value().to_string();
    let saved_raw = raw.clone();
    m.busy = true;
    app.profiles_pending = true;
    app.gate.invalidate();
    let core = app.core.clone();
    let stamp = chrono::Local::now().format("%m%d-%H%M").to_string();
    let fallback = format!("Profile-{stamp}");
    let task = cx
        .background_executor()
        .spawn(async move { core.create_profile_from_toml(&raw, &fallback) });
    cx.spawn(async move |weak, cx| {
        let res = task.await;
        let _ = weak.update(cx, |app, cx| {
            app.profiles_pending = false;
            app.gate.invalidate();
            if let Some(m) = &mut app.profile_modal {
                m.busy = false;
            }
            match res {
                Ok((new_id, profile)) => {
                    ops::refresh(app, cx);
                    if let Some(m) = &mut app.profile_modal {
                        let same_buffer = m.editor.entity_id() == editor_id
                            && m.target == expected_target
                            && m.editor.read(cx).value().as_ref() == saved_raw;
                        if same_buffer {
                            m.target = ModalTarget::SavedProfile {
                                id: new_id,
                                name: profile.name.clone(),
                            };
                            m.dirty = false;
                        }
                    }
                    app.message(tr::imported_as(profile.name));
                }
                Err(err) => app.problem(&err),
            }
            cx.notify();
        });
    })
    .detach();
    cx.notify();
}

fn apply_editor_live(app: &mut ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) {
    if app.profiles_pending || app.busy().is_some() {
        return;
    }
    app.drop_untouched_editors(cx);
    let has_proxy_draft = app.node.is_some() || app.group.is_some() || app.chain.is_some();
    let has_pending_import =
        app.batch_io.is_some() || app.pending_bundle.is_some() || app.ports.editing();
    if model::switch_blocker(app.rule.is_some(), has_proxy_draft, has_pending_import) {
        app.error(crate::i18n::profiles::ops::switch_blocker_text());
        cx.notify();
        return;
    }
    let Some(m) = &mut app.profile_modal else {
        return;
    };
    if m.busy {
        return;
    }
    let editor_id = m.editor.entity_id();
    let expected_target = m.target.clone();
    let raw = m.editor.read(cx).value().to_string();
    let saved_raw = raw.clone();
    m.busy = true;
    app.profiles_pending = true;
    app.gate.invalidate();
    let core = app.core.clone();
    crate::ui::views::connections::proxy_names(app);
    let task = cx
        .background_executor()
        .spawn(async move { core.apply_profile_toml(&raw) });
    cx.spawn(async move |weak, cx| {
        let res = task.await;
        let _ = weak.update(cx, |app, cx| {
            app.profiles_pending = false;
            app.gate.invalidate();
            if let Some(m) = &mut app.profile_modal {
                m.busy = false;
                let same_buffer = m.editor.entity_id() == editor_id
                    && m.target == expected_target
                    && m.editor.read(cx).value().as_ref() == saved_raw;
                if res.is_ok() && same_buffer {
                    m.dirty = false;
                }
            }
            match res {
                Ok(_) => {
                    app.rule_group_filter = None;
                    app.rule_screen.reset_after_profile_switch();
                    app.rule_screen.scroll_to_top();
                    app.confirm = None;
                    app.tester.result = None;
                    ops::refresh(app, cx);
                    app.message(tr::applied_live_toml());
                    ops::warn_foreign_adapters(app);
                }
                Err(err) => app.problem(&err),
            }
            cx.notify();
        });
    })
    .detach();
    cx.notify();
}

#[cfg(test)]
mod tests {
    use super::check_toml;
    use crate::i18n::{with_locale, Locale};

    #[test]
    fn repro_toml_check_invalid_retranslates_when_locale_switches() {
        let check = with_locale(Locale::Zh, || check_toml("not = [valid"));
        let zh = with_locale(Locale::Zh, || check.invalid_text().unwrap());
        let en = with_locale(Locale::En, || check.invalid_text().unwrap());
        assert_ne!(zh, en);
    }
}
