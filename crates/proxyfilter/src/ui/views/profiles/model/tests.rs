use super::*;
use crate::i18n::{with_locale, Locale};
use proxyfilter_core::profiles::{ProfileInfo, ProfileSummary};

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
        info("", "", Some("beyond display limit")),
        info("a-id", "alpha", None),
    ];
    let zh_rows = with_locale(Locale::Zh, || {
        let rows = rows(&list, Some("a-id"));
        assert_eq!(rows.len(), 4);
        // Sorted by display title case-insensitively ("bad" < "beta");
        // the synthetic overflow marker always sorts last.
        assert_eq!(rows[0].id, "a-id");
        assert_eq!(rows[0].title, "alpha");
        assert_eq!(rows[1].id, "bad");
        assert_eq!(rows[1].title, "bad");
        assert_eq!(rows[2].id, "b-id");
        assert_eq!(rows[3].kind, RowKind::Overflow);
        assert!(rows[0].is_active);
        assert_eq!(rows[1].kind, RowKind::Corrupt);
        assert_eq!(rows[1].error.as_deref(), Some("校验失败"));
        assert_eq!(rows[2].kind, RowKind::Normal);
        // Fallback titles are localized, never inferred from the raw error.
        assert_eq!(rows[3].title, "无法读取的档案");
        rows
    });
    assert_eq!(zh_rows.len(), 4);
    with_locale(Locale::En, || {
        let rows = rows(&list, Some("a-id"));
        assert_eq!(rows[3].title, "Unreadable profile");
    });
}

#[test]
fn row_summary_and_modified_text_follow_the_language() {
    let mut entry = info("p", "档案", None);
    entry.summary = Some(ProfileSummary {
        nodes: 2,
        groups: 0,
        rules: 5,
        enabled_rules: 3,
        default_action: "Direct".to_owned(),
    });
    entry.modified_ms = chrono::DateTime::from_timestamp_millis(1_700_000_000_000)
        .map(|t| t.timestamp_millis() as u64);
    with_locale(Locale::En, || {
        let rows = rows(&[entry.clone()], None);
        assert_eq!(
            rows[0].summary.as_deref(),
            Some("2 nodes · 5 rules (3 enabled) · Default: Direct")
        );
    });
    with_locale(Locale::Zh, || {
        let rows = rows(&[entry], None);
        assert_eq!(
            rows[0].summary.as_deref(),
            Some("2 个节点 · 5 条规则（启用 3）· 默认：Direct")
        );
    });
    assert!(modified_label(None).is_none());
    assert!(modified_label(Some(u64::MAX)).is_none());
}

#[test]
fn taken_names_skips_synthetic_rows_and_the_rename_target() {
    let list = vec![
        info("p1", "家宽", None),
        info("p2", "", Some("校验失败")),
        info("", "", Some("beyond display limit")),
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
