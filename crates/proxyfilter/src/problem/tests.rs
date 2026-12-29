use super::*;
use crate::i18n::{with_locale, Locale};
use proxyfilter_core::{import_config_from_str, AppConfig, ExportFormat, RuleAction};

#[test]
fn unknown_causes_and_os_messages_never_reach_users() {
    let marker = "Clash PPX 仅允许回环地址 sensitive https://user:password@private.invalid/secret";
    let untrusted = anyhow::anyhow!("{marker}");
    let os_error =
        anyhow::Error::new(io::Error::new(io::ErrorKind::PermissionDenied, marker)).context(marker);
    let unknown = Problem::from_error(&untrusted);
    let denied = Problem::from_error(&os_error);
    assert_eq!(unknown.code(), "PF0000");
    assert_eq!(denied.code(), "PF0001");
    assert_eq!(unknown.or(denied).code(), denied.code());
    assert_eq!(denied.or(unknown).code(), denied.code());
    for language in [Locale::Zh, Locale::En] {
        with_locale(language, || {
            for problem in [unknown, denied] {
                assert!(!problem.to_string().contains("private"));
                assert!(!format!("{problem:?}").contains("password"));
            }
        });
    }
}

#[test]
fn diagnoses_keep_only_the_safe_position_and_retranslate_after_a_switch() {
    let error = AppConfig {
        default_action: RuleAction::Proxy("secret".into()),
        ..AppConfig::default()
    }
    .validate()
    .unwrap_err();
    let issue = Problem::from_error(&error);
    assert_eq!(issue.code(), "PF3031");
    assert!(with_locale(Locale::En, || issue.to_string()).starts_with("Default action: "));
    assert!(with_locale(Locale::Zh, || issue.to_string()).contains("节点不存在"));
    assert!(!issue.to_string().contains("secret"));
    let positioned = anyhow::Error::new(Issue::ReversedPorts).context(Position::Rule(23));
    let problem = Problem::from_error(&positioned);
    assert!(with_locale(Locale::En, || problem.to_string()).starts_with("Rule 23:"));
    assert!(with_locale(Locale::Zh, || problem.to_string()).starts_with("第 23 条规则"));
    assert!(!problem.text().contains("23"));
    let safe = Problem::new(tr::in_use, "PF0002");
    let more_specific = Problem::from_error(&positioned.context(safe));
    assert_eq!(more_specific.code(), "PF0002");
}

#[test]
fn input_and_import_diagnostics_have_stable_codes_in_both_languages() {
    let validation = AppConfig {
        mixed_listen_addr: "0.0.0.0:99".into(),
        ..AppConfig::default()
    }
    .validate()
    .unwrap_err();
    assert_eq!(Problem::from_error(&validation).code(), "PF3012");
    for (format, raw, code) in [
        (ExportFormat::Toml, "[broken", "PF3000"),
        (ExportFormat::Json, "{\"schema_version\":998}", "PF3001"),
        (ExportFormat::Json, "{\"private\":\"secret\"}", "PF3003"),
        (ExportFormat::ClashYaml, "rules: []", "PF6210"),
        (ExportFormat::ProxifierPpx, "<invalid/>", "PF6116"),
    ] {
        let error = import_config_from_str(raw, format).unwrap_err();
        let issue = Problem::from_error(&error);
        assert_eq!(issue.code(), code, "{format:?}");
        let en = with_locale(Locale::En, || issue.to_string());
        let zh = with_locale(Locale::Zh, || issue.to_string());
        assert_ne!(en, zh);
        assert!(!en.contains("secret") && !zh.contains("secret"));
    }
    let unknown_fields = Problem::from_error(&anyhow::Error::new(Issue::UnknownFields));
    assert_eq!(unknown_fields.code(), "PF3003");
    let before = crate::i18n::current();
    let zh_text = unknown_fields.display_in(Locale::Zh);
    let en_text = unknown_fields.display_in(Locale::En);
    assert_eq!(crate::i18n::current(), before);
    assert!(zh_text.contains("未支持字段"));
    assert!(en_text.contains("unsupported fields"));
}

#[test]
fn bare_win32_error_code_is_preserved_in_display() {
    let p = Problem::new(tr::unclassified, "PF1037").with_os_error(1060);
    assert_eq!(p.code(), "PF1037");
    assert!(p.display_in(Locale::Zh).ends_with(" (Win32 1060)"));
    assert!(p.display_in(Locale::En).ends_with(" (Win32 1060)"));
    assert!(!p.text().contains("1060"));
}
