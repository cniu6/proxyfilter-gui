use super::state::Action;
use crate::i18n::{engines as tr, with_locale, Locale};
use crate::problem::Problem;
use crate::ui::gate::Edit;
use proxyfilter_core::AppConfig;

fn rebind() -> Action {
    Action::Rebind(Edit {
        field: 41,
        generation: 1,
        raw: " [::1]:42345 ".into(),
    })
}

#[test]
fn pending_action_and_consent_are_translated_at_display_time() {
    let action = rebind();
    let text = || action.warning().unwrap();
    let en = with_locale(Locale::En, text);
    let zh = with_locale(Locale::Zh, text);
    assert_ne!(en, zh);
    for warning in [en, zh] {
        assert!(warning.contains("[::1]:42345"));
    }
    for action in [
        Action::Start,
        Action::Stop,
        Action::Pac,
        Action::Mixed,
        action,
    ] {
        let en = with_locale(Locale::En, || action.success());
        let zh = with_locale(Locale::Zh, || action.success());
        assert_ne!(en, zh);
        assert!(en.is_ascii());
    }
    with_locale(Locale::En, || {
        assert!(Action::Pac
            .success()
            .contains("when the listener is running"));
        assert!(Action::Pac
            .warning()
            .unwrap()
            .contains("System proxy settings stay unchanged"));
    });
}

#[test]
fn delayed_error_keeps_a_stable_code_without_storing_or_showing_raw_diagnostics() {
    let action = rebind();
    let Some(error) = action.command(1, || (2, AppConfig::default())).err() else {
        panic!("stale edits must not be submitted");
    };
    let error = error.context("private fixture / hidden endpoint and credentials");
    let problem = Problem::from_error(&error);
    assert_eq!(problem.code(), "PF4003");
    let render = || tr::previous_failure(problem.text(), problem.code());
    let en = with_locale(Locale::En, render);
    let zh = with_locale(Locale::Zh, render);
    assert_ne!(en, zh);
    assert!(en.contains("Check the address again"));
    assert!(zh.contains("重新检查地址"));
    for message in [en, zh] {
        assert!(message.contains("PF4003"));
        assert!(!message.contains("private fixture"));
        assert!(!message.contains("42345"));
    }
}
