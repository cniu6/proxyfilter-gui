//! Same-name aggregation and search filtering for the process picker.
//! Pure functions over `picker::ProcItem`; the UI owns paging and ticking.
use super::super::picker::ProcItem;
use std::collections::HashMap;

/// One aggregated row: same-name processes collapse into a single choice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::ui::views::rules) struct ProcRow {
    pub name: String,
    /// All PIDs sharing this name, in first-seen order.
    pub pids: Vec<u32>,
    /// Any member flagged as a known proxy core; display hint only.
    pub proxy_core: bool,
}

/// Collapse same-name items, preserving first-seen order.
fn aggregate(items: &[ProcItem]) -> Vec<ProcRow> {
    let mut rows: Vec<ProcRow> = Vec::new();
    let mut at: HashMap<&str, usize> = HashMap::with_capacity(items.len());
    for item in items {
        match at.get(item.name.as_str()) {
            Some(&index) => {
                let row = &mut rows[index];
                row.pids.push(item.pid);
                row.proxy_core |= item.proxy_core;
            }
            None => {
                at.insert(item.name.as_str(), rows.len());
                rows.push(ProcRow {
                    name: item.name.clone(),
                    pids: vec![item.pid],
                    proxy_core: item.proxy_core,
                });
            }
        }
    }
    rows
}

/// Filtered total plus one page of aggregated rows.
pub(in crate::ui::views::rules) struct ProcView {
    pub total: usize,
    pub rows: Vec<ProcRow>,
}

/// Case-insensitive substring search, then a bounded page slice. The count
/// is taken before paging so the pager sees every match, not just the page.
pub(in crate::ui::views::rules) fn view(
    items: &[ProcItem],
    query: &str,
    skip: usize,
    take: usize,
) -> ProcView {
    let needle = query.trim().to_lowercase();
    let mut total = 0usize;
    let mut rows = Vec::new();
    for row in aggregate(items) {
        if !needle.is_empty() && !row.name.to_lowercase().contains(&needle) {
            continue;
        }
        if total >= skip && rows.len() < take {
            rows.push(row);
        }
        total += 1;
    }
    ProcView { total, rows }
}

#[cfg(test)]
mod tests {
    use super::view;
    use crate::ui::views::rules::picker::ProcItem;

    fn item(name: &str, pid: u32, core: bool) -> ProcItem {
        ProcItem {
            name: name.to_owned(),
            pid,
            proxy_core: core,
        }
    }

    #[test]
    fn same_names_collapse_and_flags_or_together() {
        let items = vec![
            item("chrome.exe", 10, false),
            item("xray.exe", 20, true),
            item("chrome.exe", 11, false),
            item("chrome.exe", 12, true),
        ];
        let view = view(&items, "", 0, 12);
        assert_eq!(view.total, 2);
        assert_eq!(view.rows.len(), 2);
        let chrome = &view.rows[0];
        assert_eq!(chrome.name, "chrome.exe");
        assert_eq!(chrome.pids, [10, 11, 12]);
        assert!(chrome.proxy_core, "any flagged member marks the row");
        assert_eq!(view.rows[1].name, "xray.exe");
        assert_eq!(view.rows[1].pids, [20]);
    }

    #[test]
    fn search_is_case_insensitive_and_pages_after_filtering() {
        let items: Vec<ProcItem> = (0..30)
            .map(|i| item(&format!("app{i}.exe"), i, false))
            .chain([item("CHROME.exe", 99, false)])
            .collect();
        let all = view(&items, "", 0, 12);
        assert_eq!(all.total, 31);
        assert_eq!(all.rows.len(), 12);
        let chrome = view(&items, "chrome", 0, 12);
        assert_eq!(chrome.total, 1);
        assert_eq!(chrome.rows[0].name, "CHROME.exe");
        let page = view(&items, "", 12, 12);
        assert_eq!(page.rows.len(), 12);
        assert_eq!(page.rows[0].name, "app12.exe");
        // A query matching nothing still reports zero, never a stale page.
        assert_eq!(view(&items, "zzz", 0, 12).total, 0);
    }

    #[test]
    fn out_of_range_pages_return_no_rows() {
        let items = vec![item("a.exe", 1, false), item("b.exe", 2, false)];
        let page = view(&items, "", 5, 12);
        assert_eq!(page.total, 2);
        assert!(page.rows.is_empty());
        // First-seen order is preserved, not sorted.
        let page = view(&items, "", 0, 12);
        assert_eq!(page.rows[0].name, "a.exe");
        assert_eq!(page.rows[1].name, "b.exe");
    }
}
