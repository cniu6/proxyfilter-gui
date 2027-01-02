//! Device-local settings: a rail of categories with a search above it on the
//! left, the cards of the chosen category on the right (see `rail`). A search
//! lists what it finds in every category; logs and the about page are entries
//! of the same rail.
mod about;
mod cli;
mod diag;
mod encryption;
mod group;
pub(in crate::ui) mod logs;
mod look;
pub(in crate::ui) mod migrate;
mod notices;
mod rail;
#[cfg(not(target_arch = "wasm32"))]
mod rule_data;
mod scale;
mod service;
mod start;
mod web;
mod window;

pub(in crate::ui) use encryption::{
    close_modal as close_encryption_modal, render_modal as render_encryption_modal, EncryptionModal,
};
pub(in crate::ui) use group::Group;
pub(in crate::ui) use notices::{render_dialog as render_notices_dialog, NoticesDialog};
pub(in crate::ui) use rail::Screen;
#[cfg(not(target_arch = "wasm32"))]
pub(in crate::ui) use rule_data::RuleDataForm;
pub(in crate::ui) use scale::scale_slider;
pub(in crate::ui) use web::WebForm;

use crate::ui::{ProxyFilterApp, SettingsTab};
use gpui_kit::*;

/// Render settings without probing storage on paint; live status comes from `ProxyFilterApp`.
pub(crate) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    match app.settings_tab {
        SettingsTab::General => rail::general(app, cx),
        SettingsTab::Logs => {
            let page = logs::render(app, cx).into_any_element();
            rail::page(app, page, cx)
        }
        SettingsTab::About => {
            let page = about::render(app, cx).into_any_element();
            rail::page(app, page, cx)
        }
    }
}

/// Join whole sentences the way the language writes them: no gap after a
/// full-width stop (Chinese, Japanese), one space otherwise.
fn join_sentences(parts: &[String]) -> String {
    let mut out = String::new();
    for part in parts.iter().filter(|p| !p.is_empty()) {
        if !out.is_empty() && !out.ends_with(['。', '！', '？']) {
            out.push(' ');
        }
        out.push_str(part);
    }
    out
}

#[cfg(test)]
mod join_tests {
    use super::join_sentences;

    #[test]
    fn sentences_join_per_script() {
        let zh = [
            "选择语言。".to_owned(),
            "当前语言：简体中文。".to_owned(),
            "缺失条目用英文。".to_owned(),
        ];
        assert_eq!(
            join_sentences(&zh),
            "选择语言。当前语言：简体中文。缺失条目用英文。"
        );
        let en = ["Choose.".to_owned(), "Active language: English.".to_owned()];
        assert_eq!(join_sentences(&en), "Choose. Active language: English.");
    }
}
