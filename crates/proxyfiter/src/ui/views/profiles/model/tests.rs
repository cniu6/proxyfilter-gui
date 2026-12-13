use super::*;
use proxyfiter_core::profiles::{ProfileInfo, ProfileSummary};

fn info(id: &str, name: &str, error: Option<&str>) -> ProfileInfo {
    ProfileInfo {
        id: id.to_owned(),
        name: name.to_owned(),
        summary: None,
        modified_ms: None,
        error: error.map(str::to_owned),
    }
}

#[test]
fn rows_classify_corrupt_and_overflow_and_sort_by_title() {
    let list = vec![
        info("b-id", "Beta", None),
        info("bad", "", Some("校验失败")),
        info("", "", Some("档案数量超出显示上限 128")),
        info("a-id", "alpha", None),
    ];
    let rows = rows(&list, Some("a-id"));
    assert_eq!(rows.len(), 4);
    // Sorted by display title case-insensitively ("bad" < "beta");
    // the synthetic overflow marker always sorts last.
    assert_eq!(rows[0].id, "a-id");
    assert_eq!(rows[0].title, "alpha");
    // Corrupt row falls back to its id as the title.
    assert_eq!(rows[1].id, "bad");
    assert_eq!(rows[1].title, "bad");
    assert_eq!(rows[2].id, "b-id");
    assert_eq!(rows[3].kind, RowKind::Overflow);
    assert_eq!(rows[3].title, "无法读取的档案");
    assert!(rows[0].is_active);
    assert_eq!(rows[1].kind, RowKind::Corrupt);
    assert_eq!(rows[1].error.as_deref(), Some("校验失败"));
    assert_eq!(rows[2].kind, RowKind::Normal);
}

#[test]
fn row_summary_and_modified_text() {
    let mut entry = info("p", "档案", None);
    entry.summary = Some(ProfileSummary {
        nodes: 2,
        rules: 5,
        enabled_rules: 3,
        default_action: "直连".to_owned(),
    });
    entry.modified_ms = chrono::DateTime::from_timestamp_millis(1_700_000_000_000)
        .map(|t| t.timestamp_millis() as u64);
    let rows = rows(&[entry], None);
    assert_eq!(
        rows[0].summary.as_deref(),
        Some("2 个节点 · 5 条规则（启用 3）· 默认：直连")
    );
    assert!(rows[0].modified.as_deref().unwrap().contains('-'));
    assert!(modified_label(None).is_none());
    assert!(modified_label(Some(u64::MAX)).is_none());
}

#[test]
fn active_label_covers_loading_archived_and_unarchived() {
    let list = vec![info("p1", "家宽", None)];
    assert_eq!(active_label(None, None), "读取中…");
    assert_eq!(active_label(Some("p1"), Some(&list)), "家宽");
    // An id missing from the listing still shows something stable.
    assert_eq!(active_label(Some("gone"), Some(&list)), "gone");
    assert_eq!(active_label(None, Some(&list)), "未归档");
}

#[test]
fn taken_names_skips_synthetic_rows_and_the_rename_target() {
    let list = vec![
        info("p1", "家宽", None),
        info("p2", "", Some("校验失败")),
        info("", "", Some("档案数量超出显示上限 128")),
        info("p3", "", None),
    ];
    let (names, total) = taken_names(&list, None);
    // Corrupt and nameless rows still count toward the limit but offer no
    // duplicate name; the synthetic overflow row counts for nothing.
    assert_eq!(names, vec!["家宽".to_owned()]);
    assert_eq!(total, 3);
    // Renaming p1 may keep its own name.
    let (names, _) = taken_names(&list, Some("p1"));
    assert!(names.is_empty());
}
