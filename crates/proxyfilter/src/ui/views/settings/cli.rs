//! Permanent Settings section for the always-on CLI / Agent mode.
//!
//! No enable/disable toggle is rendered because CLI subcommands are built into
//! the executable and always available.

use crate::core::cli_cmd::{agent_prompt_for, current_exe_display};
use crate::i18n::{self, settings as tr};
use crate::ui::tokens::{BODY, CAPTION, SUBCARD_RADIUS};
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::pill::semantic_badge;
use crate::ui::widgets::prose::prose;
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    scroll::ScrollableElement,
    theme::ActiveTheme,
    v_flex, Icon, Sizable, StyledExt,
};
use gpui_kit::*;

fn quote_exe(exe: &str) -> String {
    quote_exe_for(exe, cfg!(windows))
}

fn quote_exe_for(exe: &str, windows: bool) -> String {
    if windows {
        let bare_safe = !exe.is_empty()
            && !exe.ends_with('\\')
            && exe.bytes().all(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'\\' | b'/' | b':' | b'.' | b'_' | b'-')
            });
        if bare_safe {
            return exe.to_owned();
        }
        let mut out = String::with_capacity(exe.len() + 2);
        out.push('"');
        let mut backslashes = 0usize;
        for ch in exe.chars() {
            if ch == '\\' {
                backslashes += 1;
            } else if ch == '"' {
                for _ in 0..(backslashes * 2 + 1) {
                    out.push('\\');
                }
                out.push('"');
                backslashes = 0;
            } else {
                for _ in 0..backslashes {
                    out.push('\\');
                }
                backslashes = 0;
                out.push(ch);
            }
        }
        for _ in 0..(backslashes * 2) {
            out.push('\\');
        }
        out.push('"');
        out
    } else {
        let bare_safe = !exe.is_empty()
            && exe.bytes().all(|b| {
                b.is_ascii_alphanumeric()
                    || matches!(b, b'/' | b'.' | b'_' | b'-' | b'+' | b':' | b'@')
            });
        if bare_safe {
            exe.to_owned()
        } else {
            format!("'{}'", exe.replace('\'', "'\\''"))
        }
    }
}

pub(super) fn row(_app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let theme = cx.theme();
    let exe = current_exe_display();
    let quoted_exe = quote_exe(&exe);
    let quick_cmd = format!("{quoted_exe} status");
    let prompt_text = agent_prompt_for(i18n::current(), &quoted_exe);

    let cmd_for_copy = quick_cmd.clone();
    let prompt_for_copy = prompt_text.clone();

    let header = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_start()
        .justify_between()
        .gap_3()
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .items_start()
                .gap_2p5()
                .child(
                    div().pt_0p5().flex_shrink_0().child(
                        Icon::new(AssetIcon::SquareTerminal)
                            .with_size(px(16.))
                            .text_color(theme.primary),
                    ),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(
                            div()
                                .text_size(BODY)
                                .font_medium()
                                .text_color(theme.foreground)
                                .child(prose(tr::cli_title())),
                        )
                        .child(
                            div()
                                .text_size(CAPTION)
                                .text_color(theme.muted_foreground)
                                .child(prose(tr::cli_summary())),
                        ),
                ),
        )
        .child(semantic_badge(tr::cli_always_on(), theme.success, cx));

    let cmd_box = v_flex()
        .w_full()
        .min_w_0()
        .gap_1p5()
        .child(
            div()
                .text_size(CAPTION)
                .font_medium()
                .text_color(theme.muted_foreground)
                .child(prose(tr::cli_command_label())),
        )
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .id("settings-cli-cmd-preview")
                        .flex_1()
                        .min_w(px(160.))
                        .max_w_full()
                        .overflow_x_scroll()
                        .px_2p5()
                        .py_1p5()
                        .rounded(SUBCARD_RADIUS)
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.muted.opacity(0.45))
                        .text_size(CAPTION)
                        .text_color(theme.foreground)
                        .child(quick_cmd),
                )
                .child(
                    Button::new("settings-cli-copy-command")
                        .icon(AssetIcon::Copy)
                        .text_label(tr::cli_copy_command())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(cmd_for_copy.clone()));
                            this.message(tr::cli_command_copied());
                            cx.notify();
                        })),
                ),
        );

    let prompt_box = v_flex()
        .w_full()
        .min_w_0()
        .gap_1p5()
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_size(CAPTION)
                        .font_medium()
                        .text_color(theme.muted_foreground)
                        .child(prose(tr::cli_prompt_label())),
                )
                .child(
                    Button::new("settings-cli-copy-prompt")
                        .primary()
                        .icon(AssetIcon::Copy)
                        .text_label(tr::cli_copy_prompt())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(
                                prompt_for_copy.clone(),
                            ));
                            this.message(tr::cli_prompt_copied());
                            cx.notify();
                        })),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .rounded(SUBCARD_RADIUS)
                .border_1()
                .border_color(theme.border)
                .bg(theme.muted.opacity(0.45))
                .child(
                    v_flex()
                        .id("settings-cli-prompt-preview")
                        .w_full()
                        .min_w_0()
                        .max_h(px(180.))
                        .overflow_y_scrollbar()
                        .px_2p5()
                        .py_2()
                        .text_size(CAPTION)
                        .text_color(theme.foreground)
                        .child(prose(prompt_text)),
                ),
        );

    let safety = div()
        .w_full()
        .min_w_0()
        .text_size(CAPTION)
        .text_color(theme.muted_foreground)
        .child(prose(tr::cli_safety_note()));

    v_flex()
        .w_full()
        .min_w_0()
        .gap_3()
        .child(header)
        .child(cmd_box)
        .child(prompt_box)
        .child(safety)
}

#[cfg(test)]
mod tests {
    use super::quote_exe_for;

    #[test]
    fn repro_quote_exe_escapes_shell_metacharacters_and_trailing_backslashes() {
        assert_eq!(
            quote_exe_for("/usr/local/bin/proxyfilter", false),
            "/usr/local/bin/proxyfilter"
        );
        assert_eq!(
            quote_exe_for("/home/u/Tools&Apps$(id)/p'f;1", false),
            "'/home/u/Tools&Apps$(id)/p'\\''f;1'"
        );
        assert_eq!(
            quote_exe_for(r"C:\Tools\proxyfilter.exe", true),
            r"C:\Tools\proxyfilter.exe"
        );
        assert_eq!(
            quote_exe_for(r"C:\Users\A&B(1)\proxyfilter.exe", true),
            r#""C:\Users\A&B(1)\proxyfilter.exe""#
        );
        assert_eq!(
            quote_exe_for(r"C:\dir\trailing\", true),
            r#""C:\dir\trailing\\""#
        );
    }
}
