//! What the user changed about a table: dragged column widths, hidden columns
//! and the sorted column. Only changes are kept, so a new default still
//! reaches every column nobody touched.
//!
//! Each change is one line of `ui_prefs.toml`: `col.conn.app = "210"`,
//! `hide.conn.pid = "yes"`, `sort.conn = "down,desc"`. Older builds ignore
//! keys they don't know, so going back never resets the file.
use std::collections::{BTreeMap, BTreeSet};

/// Sizes of dialogs the user dragged, by name; a height of 0 follows content.
pub type DialogSizes = BTreeMap<String, (u16, u16)>;

/// Smallest and largest a saved dialog side can be.
const DIALOG_SIDE: std::ops::RangeInclusive<u16> = 100..=8192;

/// Read the value of one `dlg.<name>` line.
pub(super) fn read_dialog(dialogs: &mut DialogSizes, name: &str, value: &str) {
    let size = value.split_once(',').and_then(|(width, height)| {
        let width = width.parse().ok().filter(|w| DIALOG_SIDE.contains(w))?;
        let height = height.parse().ok();
        Some((
            width,
            height.filter(|h| *h == 0 || DIALOG_SIDE.contains(h))?,
        ))
    });
    if let Some(size) = size {
        if is_name(name) && dialogs.len() < MAX_ENTRIES {
            dialogs.insert(name.to_owned(), size);
        }
    }
}

/// Narrowest and widest a column can be dragged.
pub(crate) const COLUMN_W: std::ops::RangeInclusive<u16> = 44..=900;
/// A damaged file cannot grow these tables without bound.
const MAX_ENTRIES: usize = 256;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TablePrefs {
    widths: BTreeMap<String, u16>,
    hidden: BTreeSet<String>,
    sorts: BTreeMap<String, (String, bool)>,
}

fn id(table: &str, column: &str) -> String {
    format!("{table}.{column}")
}

/// Lowercase words joined by dots: anything else is not a key we wrote.
fn is_name(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b == b'_' || b == b'.')
}

impl TablePrefs {
    pub fn width(&self, table: &str, column: &str) -> Option<u16> {
        self.widths.get(&id(table, column)).copied()
    }

    /// `None` gives the column its own width back.
    pub fn set_width(&mut self, table: &str, column: &str, width: Option<u16>) {
        match width {
            Some(width) => {
                let width = width.clamp(*COLUMN_W.start(), *COLUMN_W.end());
                self.widths.insert(id(table, column), width);
            }
            None => {
                self.widths.remove(&id(table, column));
            }
        }
    }

    pub fn is_hidden(&self, table: &str, column: &str) -> bool {
        self.hidden.contains(&id(table, column))
    }

    pub fn set_hidden(&mut self, table: &str, column: &str, hidden: bool) {
        if hidden {
            self.hidden.insert(id(table, column));
        } else {
            self.hidden.remove(&id(table, column));
        }
    }

    pub fn sort(&self, table: &str) -> Option<(&str, bool)> {
        self.sorts
            .get(table)
            .map(|(column, desc)| (column.as_str(), *desc))
    }

    pub fn set_sort(&mut self, table: &str, sort: Option<(&str, bool)>) {
        match sort {
            Some((column, desc)) => {
                self.sorts
                    .insert(table.to_owned(), (column.to_owned(), desc));
            }
            None => {
                self.sorts.remove(table);
            }
        }
    }

    /// Every width and hidden column of one table back to its default.
    pub fn reset(&mut self, table: &str) {
        let prefix = format!("{table}.");
        self.widths.retain(|key, _| !key.starts_with(&prefix));
        self.hidden.retain(|key| !key.starts_with(&prefix));
    }

    /// Take one line of the preferences file; unknown or bad ones are skipped.
    pub(super) fn read(&mut self, key: &str, value: &str) {
        if self.widths.len() + self.hidden.len() + self.sorts.len() >= MAX_ENTRIES {
            return;
        }
        let Some((kind, name)) = key.split_once('.') else {
            return;
        };
        if !is_name(name) {
            return;
        }
        match kind {
            "col" => {
                if let Some(width) = value.parse().ok().filter(|w| COLUMN_W.contains(w)) {
                    self.widths.insert(name.to_owned(), width);
                }
            }
            "hide" if value == "yes" => {
                self.hidden.insert(name.to_owned());
            }
            "sort" => {
                if let Some((column, way)) = value.split_once(',').filter(|(c, _)| is_name(c)) {
                    self.sorts
                        .insert(name.to_owned(), (column.to_owned(), way == "desc"));
                }
            }
            _ => {}
        }
    }

    pub(super) fn write(&self, line: impl Fn(&str, &str) -> String) -> String {
        let widths = self
            .widths
            .iter()
            .map(|(name, width)| line(&format!("col.{name}"), &width.to_string()));
        let hidden = self
            .hidden
            .iter()
            .map(|name| line(&format!("hide.{name}"), "yes"));
        let sorts = self.sorts.iter().map(|(table, (column, desc))| {
            let way = if *desc { "desc" } else { "asc" };
            line(&format!("sort.{table}"), &format!("{column},{way}"))
        });
        widths.chain(hidden).chain(sorts).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::TablePrefs;

    #[test]
    fn a_table_resets_without_touching_another_or_its_sorting() {
        let mut prefs = TablePrefs::default();
        prefs.set_width("conn", "app", Some(5000));
        prefs.set_width("rules", "name", Some(200));
        prefs.set_hidden("conn", "pid", true);
        prefs.set_sort("conn", Some(("up", false)));
        assert_eq!(prefs.width("conn", "app"), Some(900), "clamped");
        prefs.reset("conn");
        assert_eq!(prefs.width("conn", "app"), None);
        assert!(!prefs.is_hidden("conn", "pid"));
        assert_eq!(prefs.width("rules", "name"), Some(200));
        assert_eq!(prefs.sort("conn"), Some(("up", false)));
    }

    #[test]
    fn damaged_lines_are_skipped_one_by_one() {
        let mut prefs = TablePrefs::default();
        for (key, value) in [
            ("col.conn.app", "wide"),
            ("col.conn.app", "3"),
            ("col.conn.APP", "120"),
            ("col.", "120"),
            ("hide.conn.pid", "maybe"),
            ("sort.conn", "down"),
            ("future", "x"),
        ] {
            prefs.read(key, value);
        }
        assert_eq!(prefs, TablePrefs::default());
        prefs.read("col.conn.app", "120");
        assert_eq!(prefs.width("conn", "app"), Some(120));
    }
}
