//! `Name` of the desktop entry that starts a program.
use crate::i18n::Locale;
use std::collections::HashMap;
#[cfg(target_os = "linux")]
use std::sync::OnceLock;

/// Entries that start something else name that other thing, not themselves.
const LAUNCHERS: [&str; 18] = [
    "sh",
    "bash",
    "zsh",
    "env",
    "sudo",
    "pkexec",
    "python",
    "python3",
    "perl",
    "ruby",
    "java",
    "node",
    "electron",
    "flatpak",
    "snap",
    "wine",
    "gtk-launch",
    "xdg-open",
];

/// The names an entry carries: the plain one and the translated ones.
#[derive(Debug, Default, Clone, PartialEq)]
struct Named {
    plain: String,
    translated: HashMap<String, String>,
}

impl Named {
    fn in_locale(&self, locale: Locale) -> &str {
        let tags: &[&str] = match locale {
            Locale::En => &[],
            Locale::Zh => &["zh_CN", "zh"],
            Locale::ZhTw => &["zh_TW", "zh_HK"],
            Locale::Ja => &["ja_JP", "ja"],
            Locale::Es => &["es_ES", "es"],
            Locale::De => &["de_DE", "de"],
            Locale::Ko => &["ko_KR", "ko"],
            Locale::Fr => &["fr_FR", "fr"],
            Locale::Ru => &["ru_RU", "ru"],
            Locale::Tr => &["tr_TR", "tr"],
            Locale::PtBr => &["pt_BR", "pt"],
            Locale::He => &["he_IL", "he"],
            Locale::Uk => &["uk_UA", "uk"],
            Locale::Ar => &["ar"],
        };
        tags.iter()
            .find_map(|tag| self.translated.get(*tag))
            .unwrap_or(&self.plain)
    }
}

/// The program an entry starts and what it calls it.
fn parse(text: &str) -> Option<(String, Named)> {
    let mut in_entry = false;
    let mut exec = None;
    let mut named = Named::default();
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
        } else if let Some((key, value)) = line.split_once('=').filter(|_| in_entry) {
            let (key, value) = (key.trim(), value.trim());
            if key == "Exec" {
                exec = crate::ui::app_icons::exec_basename(value);
            } else if key == "Name" {
                named.plain = value.to_owned();
            } else if let Some(tag) = key.strip_prefix("Name[").and_then(|k| k.strip_suffix(']')) {
                named.translated.insert(tag.to_owned(), value.to_owned());
            }
        }
    }
    let exec = exec.filter(|exec| !LAUNCHERS.contains(&exec.as_str()))?;
    (!named.plain.is_empty()).then_some((exec, named))
}

#[cfg(target_os = "linux")]
fn index() -> &'static HashMap<String, Named> {
    static INDEX: OnceLock<HashMap<String, Named>> = OnceLock::new();
    INDEX.get_or_init(|| {
        const MAX_FILES: usize = 1024;
        const MAX_BYTES: u64 = 64 * 1024;
        let mut map = HashMap::new();
        let files = crate::ui::app_icons::linux_data_dirs()
            .into_iter()
            .filter_map(|dir| std::fs::read_dir(dir.join("applications")).ok())
            .flat_map(|entries| {
                let mut files: Vec<_> = entries.flatten().map(|e| e.path()).collect();
                files.sort();
                files
            })
            .filter(|path| path.extension().is_some_and(|e| e == "desktop"))
            .take(MAX_FILES);
        for path in files {
            let small = std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= MAX_BYTES);
            if let Some((exec, named)) = small
                .then(|| std::fs::read_to_string(&path).ok())
                .flatten()
                .and_then(|text| parse(&text))
            {
                map.entry(exec).or_insert(named);
            }
        }
        map
    })
}

#[cfg(target_os = "linux")]
pub(super) fn name(path: &str) -> Option<String> {
    let file = path.rsplit('/').next()?.to_ascii_lowercase();
    let named = index().get(&file)?;
    Some(named.in_locale(crate::i18n::current()).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_names_the_program_it_starts() {
        let (exec, named) = parse(
            "[Desktop Entry]\nName=Files\nName[zh_CN]=文件\nExec=env A=1 /usr/bin/Nautilus %U\n\
             [Desktop Action new]\nName=New Window\nExec=other\n",
        )
        .unwrap();
        assert_eq!(exec, "nautilus");
        assert_eq!(named.in_locale(Locale::Zh), "文件");
        assert_eq!(named.in_locale(Locale::En), "Files");
        assert_eq!(named.in_locale(Locale::Ja), "Files");
        assert_eq!(
            parse("[Desktop Entry]\nName=Tool\nExec=python3 tool.py\n"),
            None
        );
    }
}
