//! The text pasted into bug reports. Shared with the web console's page.

/// Privacy-safe runtime diagnostics snapshot for pasting into bug reports.
/// Contains zero usernames, file paths, credentials, proxy hosts, or rule targets.
pub(crate) struct DiagnosticReport<'a> {
    pub version: &'a str,
    pub elevated: bool,
    pub locale: &'a str,
    pub theme: &'a str,
    pub backdrop: &'a str,
    pub ui_scale: u16,
    pub engine_mode: &'a str,
    pub engine_status: &'a str,
    pub rules_count: usize,
    pub nodes_count: usize,
    pub groups_count: usize,
    pub ports_count: usize,
    pub active_ports: usize,
    pub rss_mib: Option<f64>,
    pub crash_log_count: usize,
}

pub(crate) fn format_diagnostics(r: &DiagnosticReport<'_>) -> String {
    let privilege = if r.elevated {
        if cfg!(windows) {
            "Administrator"
        } else {
            "Root"
        }
    } else {
        "Standard user"
    };
    let rss = match r.rss_mib {
        Some(mib) => format!("{mib:.1} MiB"),
        None => "N/A".to_owned(),
    };
    format!(
        "ProxyFilterGUI v{ver}\n\
         OS: {os} ({arch})\n\
         Privilege: {privilege}\n\
         Locale: {locale}\n\
         Appearance: {theme} / {backdrop} / {scale}%\n\
         Engine: {mode} ({status})\n\
         Proxy ports: {active_ports}/{ports} active\n\
         Profile: {rules} rules, {nodes} nodes, {groups} groups\n\
         Memory RSS: {rss}\n\
         Crash logs: {crashes}",
        ver = r.version,
        os = std::env::consts::OS,
        arch = std::env::consts::ARCH,
        locale = r.locale,
        theme = r.theme,
        backdrop = r.backdrop,
        scale = r.ui_scale,
        mode = r.engine_mode,
        status = r.engine_status,
        active_ports = r.active_ports,
        ports = r.ports_count,
        rules = r.rules_count,
        nodes = r.nodes_count,
        groups = r.groups_count,
        crashes = r.crash_log_count,
    )
}
