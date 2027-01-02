//! Local diagnostic records: what is kept, for how long, and clearing them.
use super::join_sentences;
use super::rail::Row;
use crate::i18n::settings as tr;
use crate::ui::widgets::control::ControlExt;
use crate::ui::{
    components::{choice_group, setting_icon_row},
    Confirm, ProxyFilterApp,
};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::*;
use proxyfilter_core::Preferences;

/// Shortcuts offered for local diagnostic retention; the core accepts 1–90.
const RETENTION_CHOICES: [u16; 3] = [7, 14, 30];

pub(super) fn rows(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Vec<Row> {
    let preferences = app.core.preferences();
    let retention_options = RETENTION_CHOICES.map(|days| (days, tr::days(days)));
    let retention_row = setting_icon_row(
        AssetIcon::Cpu,
        tr::retention(),
        format!(
            "{} {} {}",
            tr::retention_summary(),
            tr::size_limit(),
            tr::privacy()
        ),
        choice_group(
            "settings-retention",
            None,
            &retention_options,
            preferences.retention_days,
            move |app, days, window, cx| {
                app.save_preferences(
                    Preferences {
                        retention_days: days,
                        ..app.core.preferences()
                    },
                    window,
                    cx,
                );
            },
            cx,
        ),
        cx,
    );

    let journal = if app.core.journal().available() {
        tr::available()
    } else {
        tr::unavailable()
    };
    let location = if crate::core::cli::default_data_dir() == app.core.data_dir {
        tr::log_location_default()
    } else {
        tr::log_location_custom()
    };
    let clear = Button::new("clear-diagnostic-logs")
        .danger()
        .icon(AssetIcon::Trash)
        .text_label(tr::clear_logs())
        .on_click(cx.listener(|this, _, _, cx| {
            this.confirm = Some(Confirm::ClearLogs);
            cx.notify();
        }));
    let crash_status = if app.crash_log_count > 0 {
        tr::diagnostic_crash_present(app.crash_log_count)
    } else {
        tr::diagnostic_crash_none().to_owned()
    };
    let diagnostics_row = setting_icon_row(
        AssetIcon::Shield,
        tr::diagnostics(),
        format!(
            "{}\n{}",
            join_sentences(&[
                tr::diagnostics_summary().to_owned(),
                journal.to_owned(),
                location.to_owned(),
            ]),
            join_sentences(&[tr::crash_log_note().to_owned(), crash_status]),
        ),
        clear,
        cx,
    );

    vec![
        Row::new(
            tr::diagnostics(),
            tr::diagnostics_summary(),
            diagnostics_row,
        ),
        Row::new(tr::retention(), tr::retention_summary(), retention_row),
    ]
}
