//! Pure view-model for the profiles page: row classification, name validation
//! and switch pre-checks. Nothing here touches GPUI or the filesystem.
mod guard;
mod names;
#[cfg(test)]
mod tests;

pub(in crate::ui) use guard::switch_blocker;
pub(in crate::ui) use names::{copy_default, name_issue};

use crate::i18n::profiles as tr;
use proxyfilter_core::profiles::{ProfileInfo, ProfileSummary};
use std::path::Path;

/// What one library entry renders as. `Overflow` is the synthetic trailing
/// hint row(`id` empty); it is never a real profile and gets no actions.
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
    /// 「Current」 badge state.
    pub is_active: bool,
    /// Localized "N nodes · M rules · default" summary, when decodable.
    pub summary: Option<String>,
    /// Local time formatted to the minute, `None` when unreadable.
    #[allow(dead_code)]
    pub modified: Option<String>,
    /// Decode hint for corrupt rows.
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

/// Apply saved visual display order on top of `rows` (overflow always stays last).
pub(in crate::ui) fn rows_ordered(
    infos: &[ProfileInfo],
    active: Option<&str>,
    order: &[String],
) -> Vec<ProfileRow> {
    let mut rows = rows(infos, active);
    rows.sort_by(|a, b| {
        let rank = |k: RowKind| match k {
            RowKind::Overflow => 2,
            _ => 0,
        };
        let pos = |id: &str| {
            order
                .iter()
                .position(|item| item == id)
                .unwrap_or(usize::MAX)
        };
        (
            rank(a.kind),
            pos(&a.id),
            a.title.to_lowercase(),
            a.id.clone(),
        )
            .cmp(&(
                rank(b.kind),
                pos(&b.id),
                b.title.to_lowercase(),
                b.id.clone(),
            ))
    });
    rows
}

pub(in crate::ui) fn load_order(data_dir: &Path) -> Vec<String> {
    let Ok(raw) = std::fs::read_to_string(data_dir.join("profile_order.json")) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<String>>(&raw)
        .map(|mut list| {
            list.truncate(256);
            list
        })
        .unwrap_or_default()
}

pub(in crate::ui) fn save_order(data_dir: &Path, order: &[String]) {
    if let Ok(json) = serde_json::to_string(order) {
        let _ = std::fs::write(data_dir.join("profile_order.json"), json);
    }
}

/// Display title: decoded name, else the file id, else a neutral fallback.
pub(in crate::ui) fn row_title(info: &ProfileInfo) -> String {
    if !info.name.is_empty() {
        info.name.clone()
    } else if !info.id.is_empty() {
        info.id.clone()
    } else {
        tr::fallback_title().to_owned()
    }
}

fn summary_text(summary: &ProfileSummary) -> String {
    tr::row_summary(
        summary.nodes,
        summary.rules,
        summary.enabled_rules,
        &summary.default_action,
    )
}

/// Summary text for the live active configuration matching saved profile rows.
pub(in crate::ui) fn live_summary(cfg: &proxyfilter_core::AppConfig) -> String {
    summary_text(&cfg.routing_profile("").summary())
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

/// Inline form state for rename/copy/new/save-as; at most one is open.
#[derive(Debug)]
pub(in crate::ui) struct ProfileForm {
    pub kind: FormKind,
    /// Inline error from the last failed submit; the input stays editable.
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub(in crate::ui) enum FormKind {
    /// 「New blank profile」— stored but not activated.
    NewBlank,
    /// 「Save current as a profile」— stored and activated.
    SaveCurrent,
    /// Row rename; the id never changes.
    Rename(String),
    /// Row duplicate; default name is 「<name> copy」.
    Copy(String),
}

#[cfg(test)]
#[allow(dead_code)]
#[derive(Debug)]
pub(in crate::ui) struct ProfileExport {
    pub id: String,
    pub format: proxyfilter_core::ExportFormat,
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
