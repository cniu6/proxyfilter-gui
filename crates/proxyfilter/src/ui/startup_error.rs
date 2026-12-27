//! Bilingual (Simplified Chinese + English) startup failure recovery window.
//!
//! Rendered when `UnifiedCore` cannot boot (e.g. corrupt config, unsupported
//! fields, future schema version, or another instance holding the data lock).
//! Both Simplified Chinese and English are always displayed simultaneously as a
//! guaranteed fallback regardless of system locale or unread preferences.
use super::shell::frame::{self, Captions, Chrome, TitleDrag};
use super::widgets::control::ControlExt;
use super::{assets, palette, tokens, typography};
use crate::i18n::{self, cli as tr, Locale};
use crate::problem::Problem;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    scroll::ScrollableElement,
    theme::ActiveTheme,
    v_flex, GlobalState, Icon, IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::path::PathBuf;

/// Structured boot error handed to the recovery window without leaking raw paths
/// or anyhow chains into user-facing notices.
pub(crate) struct StartupFailure {
    pub problem: Problem,
    pub detail: Option<String>,
    pub data_dir: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Feedback {
    Copied,
    OpenDirFailed,
}

/// Native Fluent frameless recovery screen with simultaneous Chinese + English
/// fallback copy, error code badge, safe diagnostic copy, and data folder opener.
pub(crate) struct StartupErrorView {
    failure: StartupFailure,
    feedback: Option<Feedback>,
    title_drag: bool,
}

impl StartupErrorView {
    pub(crate) fn new(failure: StartupFailure) -> Self {
        Self {
            failure,
            feedback: None,
            title_drag: false,
        }
    }

    /// The window's own top row. Under a system title bar there is none: the
    /// system already names the window and owns its buttons.
    /// Shared by the recovery, remote and unlock windows. The unlock gate passes
    /// `allow_max: false` to offer no maximize button.
    pub(super) fn titlebar<V: TitleDrag>(
        window: &Window,
        cx: &mut Context<V>,
        allow_max: bool,
    ) -> Option<Stateful<Div>> {
        let chrome = Chrome::for_window(window);
        if !chrome.owns_title_row() {
            return None;
        }
        let theme = cx.theme();
        let hover_plain = theme.secondary_hover;
        let active_plain = theme.secondary_active;
        let fg = theme.foreground;
        let mac = chrome == Chrome::Overlay;

        let brand = h_flex()
            .flex_shrink_0()
            .h_full()
            .pl(if mac {
                tokens::traffic_light_inset()
            } else {
                px(12.)
            })
            .pr_3()
            .gap_2()
            .items_center()
            .child(
                img(assets::LOGO_PNG_PATH)
                    .size(px(20.))
                    .rounded(px(5.))
                    .object_fit(ObjectFit::Contain)
                    .flex_shrink_0(),
            )
            .child(
                div()
                    .text_size(tokens::BODY)
                    .font_semibold()
                    .text_color(fg)
                    .child("ProxyFilterGUI"),
            );

        let maximized = allow_max && window.is_maximized();
        let native_btn =
            move |id: &'static str, area: WindowControlArea, icon: IconName, close: bool| {
                let (hover_bg, press_bg, hover_fg) = if close {
                    (theme.danger, theme.danger_active, theme.danger_foreground)
                } else {
                    (hover_plain, active_plain, fg)
                };
                let button = div()
                    .id(id)
                    .w(tokens::CAPTION_WIDTH)
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(fg)
                    .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                    .active(move |s| s.bg(press_bg).text_color(hover_fg))
                    .child(Icon::new(icon).small());
                frame::caption_action(button, area, maximized)
            };

        let captions = Captions::for_window(window);
        let max_icon = if maximized {
            IconName::WindowRestore
        } else {
            IconName::WindowMaximize
        };
        let controls = h_flex().h_full().flex_shrink_0().items_start().child(
            h_flex()
                .h(tokens::CAPTION_HEIGHT)
                .when(captions.min, |row| {
                    row.child(native_btn(
                        "startup-caption-min",
                        WindowControlArea::Min,
                        IconName::WindowMinimize,
                        false,
                    ))
                })
                .when(allow_max && captions.max, |row| {
                    row.child(native_btn(
                        "startup-caption-max",
                        WindowControlArea::Max,
                        max_icon,
                        false,
                    ))
                })
                .when(captions.close, |row| {
                    row.child(native_btn(
                        "startup-caption-close",
                        WindowControlArea::Close,
                        IconName::WindowClose,
                        true,
                    ))
                }),
        );

        // Keep the drag hitbox separate from `controls` so `Drag` never shadows
        // child `Min`/`Max`/`Close` hitboxes in forward paint order on Windows.
        let drag = frame::drag_row(
            h_flex()
                .id("startup-window-titlebar-drag")
                .flex_1()
                .h_full()
                .min_w_0()
                .items_center()
                .child(brand)
                .child(div().flex_1().h_full()),
            chrome,
            cx,
        );

        Some(
            h_flex()
                .id("startup-window-titlebar")
                .w_full()
                .h(tokens::SMALL_TITLEBAR_HEIGHT)
                .flex_shrink_0()
                .items_center()
                .justify_between()
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    GlobalState::suppress_text_selection(cx)
                })
                .child(drag)
                .child(controls),
        )
    }
}

impl TitleDrag for StartupErrorView {
    fn title_drag(&mut self) -> &mut bool {
        &mut self.title_drag
    }
}

fn zh(f: fn() -> &'static str) -> &'static str {
    i18n::with_locale(Locale::Zh, f)
}

fn en(f: fn() -> &'static str) -> &'static str {
    i18n::with_locale(Locale::En, f)
}

/// What to do about it, specific where the cause is known.
fn advice(code: &str) -> fn() -> &'static str {
    match code {
        "PF1001" => tr::startup_advice_running,
        "PF1024" => tr::startup_advice_access,
        _ => tr::startup_advice,
    }
}

fn bilingual(f: fn() -> &'static str) -> String {
    format!("{} / {}", zh(f), en(f))
}

/// Safe clipboard summary: version, event code and typed bilingual reason only.
/// Never includes filesystem paths, user config content or raw anyhow chains.
#[cfg(test)]
pub(crate) fn safe_diagnostic_summary(problem: Problem) -> String {
    safe_diagnostic_summary_with_detail(problem, None)
}

pub(crate) fn safe_diagnostic_summary_with_detail(
    problem: Problem,
    detail: Option<&str>,
) -> String {
    let base = format!(
        "ProxyFilterGUI v{} | {} | {} | {}",
        crate::VERSION,
        problem.code(),
        problem.display_in(Locale::Zh),
        problem.display_in(Locale::En),
    );
    match detail.filter(|d| !d.trim().is_empty()) {
        Some(d) => format!("{base} | {d}"),
        None => base,
    }
}

impl Render for StartupErrorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let dark = theme.is_dark();
        let danger_bg = palette::status_tint(theme.danger, dark);
        let code = self.failure.problem.code();
        let zh_reason = self.failure.problem.display_in(Locale::Zh);
        let en_reason = self.failure.problem.display_in(Locale::En);

        let header = h_flex()
            .w_full()
            .items_start()
            .justify_between()
            .gap_3()
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap_3()
                    .child(
                        h_flex()
                            .size(px(40.))
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .rounded(tokens::ROW_RADIUS)
                            .bg(danger_bg)
                            .border_1()
                            .border_color(theme.danger.opacity(0.32))
                            .child(
                                Icon::new(IconName::CircleX)
                                    .with_size(px(20.))
                                    .text_color(theme.danger),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_size(px(18.))
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .child(zh(tr::startup_title)),
                            )
                            .child(
                                div()
                                    .text_size(tokens::BODY)
                                    .text_color(theme.muted_foreground)
                                    .child(en(tr::startup_title)),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .px_2p5()
                    .py_1()
                    .rounded(px(6.))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(theme.danger.opacity(0.35))
                    .text_size(tokens::CAPTION)
                    .font_semibold()
                    .text_color(theme.danger)
                    .child(code),
            );

        let detail_box = h_flex()
            .w_full()
            .rounded(tokens::ROW_RADIUS)
            .bg(danger_bg)
            .border_1()
            .border_color(theme.danger.opacity(0.28))
            .overflow_hidden()
            .child(div().w(px(3.)).flex_shrink_0().bg(theme.danger))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .p_3p5()
                    .gap_2()
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(tokens::CAPTION)
                                    .font_medium()
                                    .text_color(theme.danger)
                                    .child(bilingual(tr::startup_error_label)),
                            )
                            .child(
                                div()
                                    .text_size(tokens::CAPTION)
                                    .text_color(theme.muted_foreground)
                                    .child(format!(
                                        "{}: {}",
                                        bilingual(tr::startup_code_label),
                                        code
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .text_size(tokens::BODY)
                            .font_medium()
                            .text_color(theme.foreground)
                            .child(zh_reason),
                    )
                    .child(div().w_full().h(px(1.)).bg(theme.border.opacity(0.6)))
                    .child(
                        div()
                            .text_size(tokens::BODY)
                            .text_color(theme.muted_foreground)
                            .child(en_reason),
                    )
                    .when_some(self.failure.detail.clone(), |col, detail| {
                        col.child(
                            v_flex()
                                .w_full()
                                .mt_1()
                                .px_2p5()
                                .py_2()
                                .rounded(px(6.))
                                .bg(theme.background.opacity(0.65))
                                .border_1()
                                .border_color(theme.danger.opacity(0.24))
                                .gap_1()
                                .child(
                                    div()
                                        .text_size(tokens::CAPTION)
                                        .font_medium()
                                        .text_color(theme.danger)
                                        .child(bilingual(tr::startup_detail_label)),
                                )
                                .child(
                                    div()
                                        .text_size(tokens::CAPTION)
                                        .text_color(theme.foreground)
                                        .child(detail),
                                ),
                        )
                    }),
            );

        let advice_box = v_flex()
            .w_full()
            .rounded(tokens::ROW_RADIUS)
            .bg(theme.background.opacity(0.55))
            .border_1()
            .border_color(theme.border)
            .p_3p5()
            .gap_2()
            .child(
                div()
                    .text_size(tokens::CAPTION)
                    .font_medium()
                    .text_color(theme.muted_foreground)
                    .child(bilingual(tr::startup_advice_label)),
            )
            .child(
                div()
                    .text_size(tokens::BODY)
                    .text_color(theme.foreground)
                    .child(zh(advice(code))),
            )
            .child(
                div()
                    .text_size(tokens::BODY)
                    .text_color(theme.muted_foreground)
                    .child(en(advice(code))),
            )
            .child(
                div()
                    .w_full()
                    .h(px(1.))
                    .my_0p5()
                    .bg(theme.border.opacity(0.6)),
            )
            .child(
                h_flex()
                    .w_full()
                    .items_start()
                    .gap_2()
                    .child(
                        div().pt_0p5().child(
                            Icon::new(AssetIcon::ShieldCheck)
                                .with_size(px(14.))
                                .text_color(theme.muted_foreground),
                        ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_size(tokens::CAPTION)
                                    .text_color(theme.muted_foreground)
                                    .child(zh(tr::startup_safety_note)),
                            )
                            .child(
                                div()
                                    .text_size(tokens::CAPTION)
                                    .text_color(theme.muted_foreground.opacity(0.85))
                                    .child(en(tr::startup_safety_note)),
                            ),
                    ),
            );

        let feedback_row = self.feedback.map(|fb| {
            let (icon, color, key): (IconName, Hsla, fn() -> &'static str) = match fb {
                Feedback::Copied => (IconName::CircleCheck, theme.success, tr::startup_copied),
                Feedback::OpenDirFailed => (
                    IconName::TriangleAlert,
                    theme.danger,
                    tr::startup_open_dir_failed,
                ),
            };
            h_flex()
                .w_full()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .rounded(tokens::ROW_RADIUS)
                .bg(palette::status_tint(color, dark))
                .border_1()
                .border_color(color.opacity(0.30))
                .child(Icon::new(icon).with_size(px(14.)).text_color(color))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(tokens::CAPTION)
                        .text_color(color)
                        .child(bilingual(key)),
                )
        });

        let footer = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap_2()
            .pt_1()
            .child(
                h_flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("startup-open-dir")
                            .icon(AssetIcon::FolderOpen)
                            .text_label(bilingual(tr::startup_open_dir))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if crate::system::open_folder(&this.failure.data_dir).is_err() {
                                    this.feedback = Some(Feedback::OpenDirFailed);
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        Button::new("startup-copy-diag")
                            .icon(AssetIcon::Copy)
                            .text_label(bilingual(tr::startup_copy_diag))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let text = safe_diagnostic_summary_with_detail(
                                    this.failure.problem,
                                    this.failure.detail.as_deref(),
                                );
                                cx.write_to_clipboard(ClipboardItem::new_string(text));
                                this.feedback = Some(Feedback::Copied);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                Button::new("startup-close")
                    .primary()
                    .text_label(bilingual(tr::startup_close))
                    .on_click(|_, window, _| {
                        window.remove_window();
                    }),
            );

        let card = v_flex()
            .w_full()
            .max_w(px(660.))
            .rounded(tokens::CARD_RADIUS)
            .bg(theme.secondary)
            .border_1()
            .border_color(theme.border)
            .shadow_lg()
            .p_6()
            .gap_4()
            .child(header)
            .child(detail_box)
            .child(advice_box)
            .children(feedback_row)
            .child(footer);

        v_flex()
            .id("startup-error-root")
            .role(Role::AlertDialog)
            .aria_label(tr::startup_title())
            .aria_description(format!("{} · {code}", self.failure.problem.text()))
            .size_full()
            .overflow_hidden()
            .font(typography::font())
            .text_size(tokens::BODY)
            .bg(palette::window_base(cx))
            .text_color(theme.foreground)
            .children(Self::titlebar(window, cx, true))
            .child(
                div()
                    .id("startup-error-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .child(
                        div()
                            .w_full()
                            .min_h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .p_6()
                            .child(card),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::safe_diagnostic_summary;
    use crate::problem::Problem;
    use proxyfilter_core::issue::Issue;

    #[test]
    fn startup_diagnostic_summary_is_bilingual_and_redacted() {
        let problem = Problem::from_error(&anyhow::Error::new(Issue::UnknownFields));
        let summary = safe_diagnostic_summary(problem);
        assert!(summary.contains("ProxyFilterGUI"));
        assert!(summary.contains("PF3003"));
        assert!(summary.contains("未支持字段"));
        assert!(summary.contains("unsupported fields"));
    }
}
