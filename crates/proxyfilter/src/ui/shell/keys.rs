//! Keys that work wherever focus is: changing pages, finding, pausing, and
//! moving through the connection list. They are read before focus gets them,
//! so each one first makes sure nobody else has a claim: an open dialog or
//! menu keeps all keys, and a text field keeps everything that types or edits.
use super::{navbar::TABS, NavTab};
use crate::ui::views::connections::{self, Step};
use crate::ui::views::{batch_io, settings::logs};
use crate::ui::{zoom, ProxyFilterApp, SettingsTab};
use gpui_kit::*;

/// Containers that handle their own keys while focus is inside.
const OWNERS: [&str; 3] = ["PopupMenu", "PopoverContent", "Dialog"];

pub(in crate::ui) fn install(cx: &mut Context<ProxyFilterApp>) -> Subscription {
    let app = cx.weak_entity();
    cx.intercept_keystrokes(move |event, window, cx| {
        // Before everyone else: at a small zoom this is the way back, whatever
        // has focus.
        if is_zoom_reset(&event.keystroke, cx) {
            let _ = app.update(cx, |app, cx| app.set_ui_scale(zoom::DEFAULT, window, cx));
            cx.stop_propagation();
            return;
        }
        let within = |name: &str| event.context_stack.iter().any(|ctx| ctx.contains(name));
        if OWNERS.iter().any(|name| within(name)) {
            return;
        }
        let typing = within("Input");
        let used = app
            .update(cx, |app, cx| {
                app.handle_key(&event.keystroke, typing, window, cx)
            })
            .unwrap_or(false);
        if used {
            cx.stop_propagation();
        }
    })
}

/// Ctrl+0, Cmd+0 on macOS.
fn is_zoom_reset(stroke: &Keystroke, cx: &App) -> bool {
    let keys = &stroke.modifiers;
    keys.secondary(cx) && !keys.shift && !keys.alt && stroke.key == "0"
}

/// `1`..`9` as an index into the tabs.
fn page_number(key: &str) -> Option<usize> {
    let digit = key.parse::<usize>().ok()?;
    (1..=TABS.len()).contains(&digit).then(|| digit - 1)
}

/// Tab after or before `current`, going round.
fn neighbour(current: NavTab, back: bool) -> NavTab {
    let at = TABS.iter().position(|tab| *tab == current).unwrap_or(0);
    let step = if back { TABS.len() - 1 } else { 1 };
    TABS[(at + step) % TABS.len()]
}

impl ProxyFilterApp {
    /// Returns whether the key was used here.
    fn handle_key(
        &mut self,
        stroke: &Keystroke,
        typing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let keys = &stroke.modifiers;
        let key = stroke.key.as_str();
        if self.overlay_open || !self.onboarded {
            return false;
        }
        let main = keys.secondary(cx);
        let plain = !keys.modified();
        // Text picked in a hover panel. Nothing holds focus there, so the
        // window's own copy binding never sees the key.
        if main && !typing && !keys.shift && !keys.alt && key == "c" {
            let picked = gpui_kit::base::TextSelection::selected_text(window, cx);
            if !picked.trim().is_empty() {
                cx.write_to_clipboard(ClipboardItem::new_string(picked.trim().to_owned()));
                return true;
            }
        }
        if main
            && !typing
            && !keys.shift
            && !keys.alt
            && key == "v"
            && self.active_tab == NavTab::Rules
            && self.rule.is_none()
            && self.busy().is_none()
        {
            batch_io::paste_rules(self, window, cx);
            return true;
        }
        if keys.control && key == "tab" && !keys.alt {
            self.open_page(neighbour(self.active_tab, keys.shift));
            cx.notify();
            return true;
        }
        if main && !keys.shift && !keys.alt {
            if let Some(index) = page_number(key) {
                self.open_page(TABS[index]);
                cx.notify();
                return true;
            }
            if key == "f" {
                self.focus_search(window, cx);
                return true;
            }
        }
        if key == "f1" && plain
            || !typing && !main && !keys.alt && stroke.key_char.as_deref() == Some("?")
        {
            self.desk.shortcuts_open = true;
            cx.notify();
            return true;
        }
        if !typing && plain && key == "/" {
            self.focus_search(window, cx);
            return true;
        }
        if !typing && keys.alt && !main && !keys.shift && key == "left" {
            self.go_back(window, cx);
            return true;
        }
        if key == "escape" && plain && self.escape(typing, window, cx) {
            return true;
        }
        if self.active_tab == NavTab::Connections && self.busy().is_none() {
            return self.connection_key(stroke, typing, window, cx);
        }
        if self.live_log_open() && !typing && main && !keys.shift && !keys.alt {
            return logs::shortcut(self, key, cx);
        }
        false
    }

    /// Clear what narrows the page, then what is picked on it.
    fn escape(&mut self, typing: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if typing {
            let search = match self.active_tab {
                NavTab::Settings => Some(self.settings_page.search().entity()),
                _ => self.page_search().map(|(field, _)| field.entity()),
            };
            let Some(search) = search else {
                return false;
            };
            if !search.read(cx).focus_handle(cx).is_focused(window) {
                return false;
            }
            if search.read(cx).value().is_empty() {
                window.blur(cx);
            } else {
                search.update(cx, |input, cx| input.set_value("", window, cx));
            }
            cx.notify();
            return true;
        }
        if self.active_tab == NavTab::Connections {
            return connections::clear_picks(self, cx);
        }
        self.live_log_open() && logs::escape(self, cx)
    }

    fn live_log_open(&self) -> bool {
        self.active_tab == NavTab::Settings
            && self.settings_tab == SettingsTab::Logs
            && self.busy().is_none()
    }

    fn connection_key(
        &mut self,
        stroke: &Keystroke,
        typing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let keys = &stroke.modifiers;
        let main = keys.secondary(cx);
        let key = stroke.key.as_str();
        // From the search box, Down enters the results.
        if typing {
            let from_search = key == "down"
                && !keys.modified()
                && self
                    .conn_search
                    .entity()
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window);
            if from_search {
                window.blur(cx);
                connections::step(self, Step::First, false, cx);
            }
            return from_search;
        }
        if main && !keys.alt && !keys.shift {
            return match key {
                "a" => connections::tick_all(self, cx),
                "c" => connections::copy_picks(self, cx),
                _ => false,
            };
        }
        if main || keys.alt || keys.control {
            return false;
        }
        let step = match key {
            "up" => Some(Step::By(-1)),
            "down" => Some(Step::By(1)),
            "pageup" => Some(Step::Screen(-1)),
            "pagedown" => Some(Step::Screen(1)),
            "home" => Some(Step::First),
            "end" => Some(Step::Last),
            _ => None,
        };
        if let Some(step) = step {
            // A focused button keeps the page keys out of its way.
            window.blur(cx);
            connections::step(self, step, keys.shift, cx);
            return true;
        }
        if keys.shift {
            return false;
        }
        match key {
            "left" => connections::unfold(self, false, cx),
            "right" => connections::unfold(self, true, cx),
            // A focused button is pressed with these keys.
            "enter" if window.focused(cx).is_none() => connections::open_pick(self, cx),
            "space" if window.focused(cx).is_none() => connections::tick_pick(self, cx),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{neighbour, page_number, NavTab};

    #[test]
    fn digits_open_pages_in_tab_order_and_cycling_wraps() {
        assert_eq!(page_number("1"), Some(0));
        assert_eq!(page_number("9"), Some(8));
        for other in ["0", "f", "10", ""] {
            assert_eq!(page_number(other), None);
        }
        assert_eq!(neighbour(NavTab::Overview, true), NavTab::Settings);
        assert_eq!(neighbour(NavTab::Settings, false), NavTab::Overview);
        assert_eq!(neighbour(NavTab::Overview, false), NavTab::Connections);
    }
}
