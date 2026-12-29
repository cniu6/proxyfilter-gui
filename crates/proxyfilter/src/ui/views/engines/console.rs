//! The install view: a small terminal that follows an install while it runs,
//! so a failure can be read and copied where it happened.
use super::availability::Fix;
use crate::i18n::engines as tr;
use crate::ui::palette;
use gpui_kit::component::theme::ActiveTheme;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Lines drawn at once; copying still takes everything kept.
const SHOWN_LINES: usize = 500;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum Outcome {
    Running,
    Done,
    /// The system's authorization prompt was refused.
    Denied,
    /// The exit code for packages, the reason for drivers.
    Failed(String),
}

/// The install that is running, or the last one that ran.
pub(in crate::ui) struct InstallConsole {
    pub(in crate::ui) kind: Fix,
    pub(in crate::ui) output: String,
    pub(in crate::ui) outcome: Outcome,
    pub(in crate::ui) scroll: ScrollHandle,
}

impl InstallConsole {
    pub(in crate::ui) fn new(kind: Fix) -> Self {
        Self {
            kind,
            output: String::new(),
            outcome: Outcome::Running,
            scroll: ScrollHandle::new(),
        }
    }

    /// Take what has been printed so far and keep the newest line in sight.
    pub(in crate::ui) fn show(&mut self, raw: &str) {
        let text = tidy(raw);
        if text != self.output {
            self.output = text;
            self.scroll.scroll_to_bottom();
        }
    }

    pub(in crate::ui) fn title(&self) -> &'static str {
        match self.kind {
            Fix::Packages => tr::deps_title(),
            Fix::Drivers => tr::drivers_title(),
            Fix::Ndis => tr::ndis_title(),
        }
    }

    pub(in crate::ui) fn status(&self) -> String {
        match (&self.outcome, self.kind) {
            (Outcome::Running, Fix::Packages) => tr::deps_installing().to_owned(),
            (Outcome::Running, Fix::Drivers) => tr::drivers_downloading().to_owned(),
            (Outcome::Running, Fix::Ndis) => tr::ndis_installing().to_owned(),
            (Outcome::Done, Fix::Ndis) => tr::ndis_installed().to_owned(),
            (Outcome::Failed(reason), Fix::Ndis) => tr::ndis_failed(reason),
            (Outcome::Done, Fix::Packages) => tr::deps_ok().to_owned(),
            (Outcome::Done, Fix::Drivers) => tr::drivers_download_ok().to_owned(),
            (Outcome::Denied, _) => tr::deps_denied().to_owned(),
            (Outcome::Failed(code), Fix::Packages) => tr::deps_failed(code),
            (Outcome::Failed(reason), Fix::Drivers) => tr::drivers_download_fail(reason),
        }
    }
}

/// Command output as plain text: colour codes are dropped, and a carriage
/// return rewrites its line the way a progress bar does in a terminal.
fn tidy(raw: &str) -> String {
    let mut plain = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        match c {
            // `ESC [ … letter`, or `ESC` and one more character.
            '\u{1b}' => {
                if chars.next() == Some('[') {
                    chars.by_ref().find(|c| ('@'..='~').contains(c));
                }
            }
            '\n' | '\r' | '\t' => plain.push(c),
            c if c.is_control() => {}
            c => plain.push(c),
        }
    }
    let mut text = String::with_capacity(plain.len());
    for line in plain.split_inclusive('\n') {
        let (body, end) = match line.strip_suffix('\n') {
            Some(body) => (body, "\n"),
            None => (line, ""),
        };
        let body = body.trim_end_matches('\r');
        text.push_str(body.rsplit('\r').next().unwrap_or(body));
        text.push_str(end);
    }
    text
}

/// A dark, monospaced box that scrolls. `tall` holds its full height from the
/// start, so it does not jump while output arrives.
pub(in crate::ui) fn terminal(
    id: &'static str,
    text: &str,
    scroll: &ScrollHandle,
    tall: bool,
    cx: &App,
) -> AnyElement {
    let skipped = text.lines().count().saturating_sub(SHOWN_LINES);
    div()
        .id(id)
        .w_full()
        .map(|this| match tall {
            true => this.h(px(220.)).min_h(px(96.)),
            false => this.max_h(px(220.)),
        })
        .overflow_y_scroll()
        .track_scroll(scroll)
        .rounded(px(8.))
        .bg(palette::terminal_surface())
        .text_color(palette::terminal_ink())
        .font_family(cx.theme().mono_font_family.clone())
        .text_size(px(12.))
        .p_2()
        .children(text.lines().skip(skipped).map(|line| {
            // An empty line still takes its height.
            let line = if line.is_empty() { " " } else { line };
            div().w_full().child(line.to_owned())
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::tidy;

    #[test]
    fn output_reads_like_it_does_in_a_terminal() {
        assert_eq!(tidy("\u{1b}[32mOK\u{1b}[0m done\n"), "OK done\n");
        assert_eq!(tidy("10%\r50%\r100%\r\nnext\r\n"), "100%\nnext\n");
        assert_eq!(tidy("a\u{7}b\n\n进行中"), "ab\n\n进行中");
    }
}
