//! The name people know a program by, such as "Microsoft Edge" for
//! `msedge.exe`, read from the program itself: the version resource on Windows,
//! the application bundle on macOS, the desktop entry on Linux. Rules still
//! match the file name, so the file name is always shown beside it: anyone can
//! give a program any name.
use gpui_kit::component::theme::ActiveTheme;
use gpui_kit::*;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

#[cfg(windows)]
mod windows;

const MAX_ENTRIES: usize = 512;
const MAX_CHARS: usize = 64;

type Names = HashMap<(u8, String), Option<Arc<str>>>;

static NAMES: OnceLock<Mutex<Names>> = OnceLock::new();

/// The friendly name of the program at `path`, when it says more than the file
/// name does. Read once per program.
pub(crate) fn friendly(path: &str) -> Option<Arc<str>> {
    let path = path.trim();
    if !path.contains(['/', '\\']) {
        return None;
    }
    let key = (crate::i18n::current() as u8, path.to_owned());
    let names = NAMES.get_or_init(Mutex::default);
    if let Ok(known) = names.lock() {
        if let Some(name) = known.get(&key) {
            return name.clone();
        }
    }
    let name = read(path).and_then(|name| worth_showing(&name, path));
    if let Ok(mut known) = names.lock() {
        if known.len() >= MAX_ENTRIES {
            known.clear();
        }
        known.insert(key, name.clone());
    }
    name
}

/// A friendly name keeps its room; what stands after it gives way first.
pub(crate) fn name_span(name: String) -> Div {
    div().flex_shrink_0().max_w_full().truncate().child(name)
}

/// The file name in grey, after a friendly name.
pub(crate) fn file_tag(file_name: &str, cx: &App) -> Div {
    div()
        .min_w_0()
        .truncate()
        .text_color(cx.theme().muted_foreground)
        .child(file_name.to_owned())
}

/// What a list calls the program: its friendly name, else `file_name`.
pub(crate) fn title(path: &str, file_name: &str) -> String {
    friendly(path).map_or_else(|| file_name.to_owned(), |name| name.to_string())
}

/// Printable and bounded, and not just the file name over again.
fn worth_showing(name: &str, path: &str) -> Option<Arc<str>> {
    let name: String = name
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .take(MAX_CHARS)
        .collect();
    let name = name.trim();
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    let same = |other: &str| name.to_lowercase() == other.to_lowercase();
    (!name.is_empty() && !same(file) && !same(stem)).then(|| name.into())
}

#[cfg(windows)]
fn read(path: &str) -> Option<String> {
    windows::description(path)
}

/// The name Finder shows for the bundle the executable belongs to.
#[cfg(target_os = "macos")]
fn read(path: &str) -> Option<String> {
    use objc2_foundation::{NSFileManager, NSString};

    let bundle = &path[..path.rfind(".app/")? + 4];
    if !std::path::Path::new(bundle).exists() {
        return None;
    }
    let name = NSFileManager::defaultManager()
        .displayNameAtPath(&NSString::from_str(bundle))
        .to_string();
    Some(name.strip_suffix(".app").unwrap_or(&name).to_owned())
}

#[cfg(target_os = "linux")]
fn read(path: &str) -> Option<String> {
    linux::name(path)
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn read(_path: &str) -> Option<String> {
    None
}

#[cfg(any(target_os = "linux", test))]
mod linux;

#[cfg(test)]
mod tests {
    use super::{friendly, worth_showing};

    #[test]
    fn a_name_is_shown_only_when_it_adds_to_the_file_name() {
        let shown = |name, path| worth_showing(name, path).map(|n| n.to_string());
        let edge = r"C:\Program Files\Edge\msedge.exe";
        assert_eq!(
            shown(" Microsoft Edge ", edge).as_deref(),
            Some("Microsoft Edge")
        );
        assert_eq!(shown("MSEdge", edge), None);
        assert_eq!(shown("msedge.exe", edge), None);
        assert_eq!(shown("  ", edge), None);
        assert_eq!(
            shown("Ed\u{202e}ge\n Beta", edge).as_deref(),
            Some("Edge Beta")
        );
        assert_eq!(friendly("msedge.exe"), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_programs_are_named_by_their_version_resource() {
        let root = std::env::var("SystemRoot").expect("Windows sets SystemRoot");
        let name = friendly(&format!(r"{root}\System32\cmd.exe")).expect("cmd.exe has one");
        assert!(name.to_lowercase() != "cmd" && name.chars().count() > 3);
    }
}
