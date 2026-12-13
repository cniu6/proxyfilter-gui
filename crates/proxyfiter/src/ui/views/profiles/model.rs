//! Pure view-model for the profiles page: row classification and text, name
//! validation mapping, import diff lines and the switch pre-check. Nothing
//! here touches GPUI or the filesystem, so every rule is unit-testable.
mod diff;
mod guard;
mod names;
#[cfg(test)]
mod tests;

pub(in crate::ui) use diff::{import_diff, DiffBase};
pub(in crate::ui) use guard::switch_blocker;
pub(in crate::ui) use names::{copy_default, name_issue, name_issue_text};

use proxyfiter_core::profiles::{ProfileInfo, ProfileSummary};
use proxyfiter_core::RuleAction;

/// What one library entry renders as. `Overflow` is the synthetic trailing
/// hint row (`id` empty); it is never a real profile and gets no actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum RowKind {
    Normal,
    /// Decoded file failed validation; only delete stays available.
    Corrupt,
    /// Synthetic "list too long" marker appended by `ProfileLibrary::list`.
    Overflow,
}

/// One rendered row; all strings are already display-ready.
#[derive(Debug)]
pub(in crate::ui) struct ProfileRow {
    pub id: String,
    /// Display title: decoded name, else the file id, else a neutral fallback.
    pub title: String,
    pub kind: RowKind,
    /// 「当前」 badge state.
    pub is_active: bool,
    /// 「N 个节点 · M 条规则（启用 K）· 默认：…」 or `None` when undecodable.
    pub summary: Option<String>,
    /// Local time formatted to the minute, `None` when unreadable.
    pub modified: Option<String>,
    /// Warning text for corrupt rows.
    pub error: Option<String>,
}

/// Classify, label and stably sort the library listing. Sort key is the
/// display title (case-insensitive) then id; overflow markers always last.
pub(in crate::ui) fn rows(infos: &[ProfileInfo], active: Option<&str>) -> Vec<ProfileRow> {
    let mut rows: Vec<ProfileRow> = infos
        .iter()
        .map(|info| {
            let kind = if info.id.is_empty() {
                RowKind::Overflow
            } else if info.error.is_some() {
                RowKind::Corrupt
            } else {
                RowKind::Normal
            };
            ProfileRow {
                id: info.id.clone(),
                title: row_title(info),
                kind,
                is_active: !info.id.is_empty() && active == Some(info.id.as_str()),
                summary: info.summary.as_ref().map(summary_text),
                modified: modified_label(info.modified_ms),
                error: info.error.clone(),
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        let rank = |k: RowKind| match k {
            RowKind::Overflow => 2,
            _ => 0,
        };
        (rank(a.kind), a.title.to_lowercase(), a.id.clone()).cmp(&(
            rank(b.kind),
            b.title.to_lowercase(),
            b.id.clone(),
        ))
    });
    rows
}

/// Display title: decoded name, else the file id, else a neutral fallback.
pub(in crate::ui) fn row_title(info: &ProfileInfo) -> String {
    if !info.name.is_empty() {
        info.name.clone()
    } else if !info.id.is_empty() {
        info.id.clone()
    } else {
        "无法读取的档案".to_owned()
    }
}

fn summary_text(summary: &ProfileSummary) -> String {
    format!(
        "{} 个节点 · {} 条规则（启用 {}）· 默认：{}",
        summary.nodes, summary.rules, summary.enabled_rules, summary.default_action
    )
}

/// `modified_ms` is epoch milliseconds; render local time to the minute.
/// Anything outside the representable range simply hides the label.
pub(in crate::ui) fn modified_label(modified_ms: Option<u64>) -> Option<String> {
    let ms = i64::try_from(modified_ms?).ok()?;
    let time = chrono::DateTime::from_timestamp_millis(ms)?;
    Some(
        time.with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H:%M")
            .to_string(),
    )
}

/// Neutral label for the fallback action, shared by the summary box and the
/// import diff so both pages describe actions identically.
pub(in crate::ui) fn action_label(action: &RuleAction) -> &'static str {
    match action {
        RuleAction::Direct => "直连",
        RuleAction::Block => "阻断",
        RuleAction::Proxy(_) => "指定代理",
        RuleAction::DirectNic(_) => "指定网卡",
        RuleAction::AdaptiveGroup {
            fallback_direct: true,
            ..
        } => "自适应代理，允许回退直连",
        RuleAction::AdaptiveGroup { .. } => "自适应代理，不回退直连",
    }
}

/// Inline form state for rename/copy/new/save-as; at most one is open.
#[derive(Debug)]
pub(in crate::ui) struct ProfileForm {
    pub kind: FormKind,
    /// Inline error from the last failed submit; the input stays editable.
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub(in crate::ui) enum FormKind {
    /// 「新建空白档案」— stored but not activated.
    NewBlank,
    /// 「保存当前为新档案」— stored and activated.
    SaveCurrent,
    /// Row rename; the id never changes.
    Rename(String),
    /// Row duplicate; default name is 「<原名> 副本」.
    Copy(String),
}

/// Row export picker state: which profile id is expanding its format row.
#[derive(Debug)]
pub(in crate::ui) struct ProfileExport {
    pub id: String,
    pub format: proxyfiter_core::ExportFormat,
}

/// 「活动档案：…」 label for the current-config card. `infos` is the cache
/// listing; `None` means the first read has not landed yet.
pub(in crate::ui) fn active_label(active: Option<&str>, infos: Option<&[ProfileInfo]>) -> String {
    let Some(infos) = infos else {
        return "读取中…".to_owned();
    };
    match active {
        Some(id) => infos
            .iter()
            .find(|info| info.id == id)
            .map(row_title)
            .unwrap_or_else(|| id.to_owned()),
        None => "未归档".to_owned(),
    }
}

/// Display names of real profiles plus the real-profile count, for the
/// inline form's duplicate/limit checks. `exclude_id` skips one row so a
/// rename may keep its own name; the synthetic overflow row never counts.
pub(in crate::ui) fn taken_names(
    infos: &[ProfileInfo],
    exclude_id: Option<&str>,
) -> (Vec<String>, usize) {
    let mut names = Vec::new();
    let mut total = 0;
    for info in infos {
        if info.id.is_empty() {
            continue;
        }
        total += 1;
        if exclude_id == Some(info.id.as_str()) {
            continue;
        }
        if !info.name.is_empty() {
            names.push(info.name.clone());
        }
    }
    (names, total)
}
