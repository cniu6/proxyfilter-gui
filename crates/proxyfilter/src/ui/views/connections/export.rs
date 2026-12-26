//! Save the list on screen as a CSV file, in the order and with the filters
//! it has. Local addresses and file paths stay out, as in the copied summary.
use super::{common, display, tr, visible};
use crate::i18n::desk;
use crate::ui::ProxyFilterApp;
use gpui_kit::*;
use proxyfilter_core::ConnectionRecord;

/// A spreadsheet runs text that starts like a formula; an apostrophe in front
/// keeps it text. Quotes are doubled and every field is quoted.
fn field(text: &str) -> String {
    let guard = text.starts_with(['=', '+', '-', '@', '\t', '\r']);
    format!(
        "\"{}{}\"",
        if guard { "'" } else { "" },
        text.replace('"', "\"\"")
    )
}

fn csv(rows: &[&ConnectionRecord], names: &display::ProxyNames) -> String {
    let head = [
        tr::app(),
        desk::col_pid(),
        tr::col_protocol(),
        tr::target(),
        tr::action(),
        tr::rule_or_policy(),
        tr::col_state(),
        tr::col_down(),
        tr::col_up(),
        tr::col_duration(),
    ];
    // Excel reads the byte order mark as "this is UTF-8".
    let mut out = String::from("\u{feff}");
    out.push_str(&head.map(field).join(","));
    out.push_str("\r\n");
    for row in rows {
        let line = [
            field(display::process_name(row)),
            row.pid.to_string(),
            field(common::transport(row.protocol)),
            field(&display::endpoint(&row.dst_host, row.dst_port)),
            field(&display::action_named(row, names)),
            field(&display::rule(row)),
            field(display::state_label(row.state)),
            row.down_bytes.to_string(),
            row.up_bytes.to_string(),
            format!("{:.3}", row.lifetime_ms as f64 / 1000.),
        ];
        out.push_str(&line.join(","));
        out.push_str("\r\n");
    }
    out
}

pub(in crate::ui) fn export_csv(
    app: &mut ProxyFilterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let rows = visible(app, cx);
    let count = rows.len();
    let text = csv(&rows, &super::proxy_names(app));
    let name = format!(
        "connections-{}-{count}.csv",
        chrono::Local::now().format("%Y%m%d-%H%M%S")
    );
    let home = std::env::home_dir().unwrap_or_default();
    let picked = crate::ui::views::profiles::file_dialog::prompt_new_path(&home, &name, cx);
    cx.spawn_in(window, async move |weak, cx| {
        let path = match picked.await {
            Some(Some(path)) => path,
            Some(None) => return,
            // No file dialog, as on Linux without a desktop portal.
            _ => {
                let _ = weak.update(cx, |app, cx| {
                    app.warn(desk::no_dialog());
                    cx.notify();
                });
                return;
            }
        };
        let saved = cx
            .background_executor()
            .spawn(async move { crate::core::save_file(&path, text.as_bytes()) })
            .await;
        let _ = weak.update(cx, |app, cx| {
            match saved {
                Ok(()) => app.success(desk::exported(count)),
                Err(_) => app.warn(desk::export_failed()),
            }
            cx.notify();
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn a_file_opens_as_text_and_hides_what_the_table_hides() {
        let mut row = super::super::tests::row(3);
        row.pid = 9;
        row.process_name = "=HYPERLINK(\"x\")".into();
        row.dst_host = "a,b".into();
        let text = csv(&[&row], &Default::default());
        assert!(text.starts_with('\u{feff}'));
        let line = text.lines().nth(1).unwrap();
        assert!(line.starts_with("\"'=HYPERLINK(\"\"x\"\")\",9,"), "{line}");
        assert!(line.contains("\"a,b:443\""));
        assert!(!text.contains("private/"));
        assert_eq!(text.lines().count(), 2);
    }
}
