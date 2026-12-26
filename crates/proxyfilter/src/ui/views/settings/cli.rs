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

#[cfg_attr(windows, allow(dead_code))]
fn quote_exe_unix(exe: &str) -> String {
    let is_safe = |c: char| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '+');
    if !exe.is_empty() && exe.chars().all(is_safe) {
        return exe.to_owned();
    }
    format!("'{}'", exe.replace('\'', "'\\''"))
}

#[cfg_attr(not(windows), allow(dead_code))]
fn quote_exe_windows(exe: &str) -> String {
    let is_safe = |c: char| {
        c.is_ascii_alphanumeric() || matches!(c, '\\' | '/' | ':' | '.' | '_' | '-' | '+')
    };
    if !exe.is_empty() && exe.chars().all(is_safe) {
        return exe.to_owned();
    }
    // Windows CommandLineToArgvW double-quote escaping: double backslashes
    // only before an embedded quote or the closing quote so paths stay readable.
    let mut out = String::with_capacity(exe.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for ch in exe.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                for _ in 0..(backslashes * 2 + 1) {
                    out.push('\\');
                }
                out.push('"');
                backslashes = 0;
            }
            _ => {
                for _ in 0..backslashes {
                    out.push('\\');
                }
                backslashes = 0;
                out.push(ch);
            }
        }
    }
    for _ in 0..(backslashes * 2) {
        out.push('\\');
    }
    out.push('"');
    out
}

fn quote_exe(exe: &str) -> String {
    #[cfg(windows)]
    {
        quote_exe_windows(exe)
    }
    #[cfg(not(windows))]
    {
        quote_exe_unix(exe)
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
    use super::{quote_exe_unix, quote_exe_windows};

    #[test]
    fn unix_quoting_leaves_safe_paths_plain_and_single_quotes_metacharacters() {
        assert_eq!(
            quote_exe_unix("/usr/local/bin/proxyfilter"),
            "/usr/local/bin/proxyfilter"
        );
        assert_eq!(quote_exe_unix(""), "''");
        assert_eq!(
            quote_exe_unix("/Applications/Proxy Filter/proxyfilter"),
            "'/Applications/Proxy Filter/proxyfilter'"
        );
        assert_eq!(
            quote_exe_unix("/tmp/$(id)/a'b\"c;d/proxyfilter"),
            "'/tmp/$(id)/a'\\''b\"c;d/proxyfilter'"
        );
        assert_eq!(quote_exe_unix("~/bin/proxyfilter"), "'~/bin/proxyfilter'");
    }

    #[test]
    fn windows_quoting_handles_spaces_metacharacters_quotes_and_trailing_backslashes() {
        assert_eq!(
            quote_exe_windows(r"C:\Tools\proxyfilter.exe"),
            r"C:\Tools\proxyfilter.exe"
        );
        assert_eq!(quote_exe_windows(""), "\"\"");
        assert_eq!(
            quote_exe_windows(r"C:\Program Files\ProxyFilter\proxyfilter.exe"),
            r#""C:\Program Files\ProxyFilter\proxyfilter.exe""#
        );
        assert_eq!(
            quote_exe_windows(r"C:\Users\a&b\proxyfilter.exe"),
            r#""C:\Users\a&b\proxyfilter.exe""#
        );
        assert_eq!(
            quote_exe_windows(r#"C:\dir\a"b\proxyfilter.exe"#),
            r#""C:\dir\a\"b\proxyfilter.exe""#
        );
        assert_eq!(quote_exe_windows(r#"C:\dir\a\"b"#), r#""C:\dir\a\\\"b""#);
        assert_eq!(quote_exe_windows(r"C:\my dir\"), r#""C:\my dir\\""#);
    }
}
