#[cfg(target_os = "linux")]
use super::*;

/// All GNOME keys this module writes or restores.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GnomeProxySnapshot {
    pub mode: String,
    pub http_host: String,
    pub http_port: String,
    pub https_host: String,
    pub https_port: String,
    pub autoconfig_url: String,
    pub socks_host: String,
    pub socks_port: String,
    /// Raw GVariant list text so lists restore exactly.
    pub ignore_hosts: String,
}

/// Warnings that mean the write never reached dconf.
pub(crate) fn setting_not_saved(stderr: &str) -> bool {
    stderr.contains("failed to commit changes to dconf")
        || stderr.contains("'memory' GSettings backend")
}

fn get<R: CommandRunner>(runner: &R, schema: &str, key: &str) -> Result<String> {
    let out = invoke(runner, "gsettings", &["get", schema, key])?;
    ensure!(
        out.success,
        "gsettings get {schema} {key} 失败: {}",
        out.stderr.trim()
    );
    Ok(parse_gvariant_string(&out.stdout).unwrap_or_else(|| out.stdout.trim().to_owned()))
}

fn get_raw<R: CommandRunner>(runner: &R, schema: &str, key: &str) -> Result<String> {
    let out = invoke(runner, "gsettings", &["get", schema, key])?;
    ensure!(
        out.success,
        "gsettings get {schema} {key} 失败: {}",
        out.stderr.trim()
    );
    Ok(out.stdout.trim().to_owned())
}

fn set<R: CommandRunner>(runner: &R, schema: &str, key: &str, value: &str) -> Result<()> {
    let out = invoke(runner, "gsettings", &["set", schema, key, value])?;
    let stderr = out.stderr;
    ensure!(
        out.success,
        "gsettings set {schema} {key} 失败: {}",
        stderr.trim()
    );
    // gsettings exits 0 even when nothing was saved (no session bus or the
    // in-memory backend), so a "success" there would be a lie.
    ensure!(
        !setting_not_saved(&stderr),
        "gsettings 没有保存设置（找不到桌面会话的 D-Bus，常见于 sudo/root 或无桌面环境）: {}",
        stderr.trim()
    );
    Ok(())
}

pub fn read_status<R: CommandRunner>(runner: &R) -> Result<SystemProxyStatus> {
    let mode = get(runner, "org.gnome.system.proxy", "mode")?;
    let http_host = get(runner, "org.gnome.system.proxy.http", "host").unwrap_or_default();
    let http_port = get(runner, "org.gnome.system.proxy.http", "port").unwrap_or_default();
    let pac = get(runner, "org.gnome.system.proxy", "autoconfig-url").unwrap_or_default();
    let ignore = get_raw(runner, "org.gnome.system.proxy", "ignore-hosts").unwrap_or_default();
    let bypass = {
        let hosts = parse_gvariant_list(&ignore);
        (!hosts.is_empty()).then(|| hosts.join(";"))
    };
    Ok(SystemProxyStatus {
        enabled: mode == "manual",
        server: (!http_host.is_empty()).then(|| format_server_str(&http_host, &http_port)),
        bypass,
        pac_url: (mode == "auto" && !pac.is_empty()).then_some(pac),
        platform_note: format!("Linux GNOME gsettings (mode={mode})"),
    })
}

pub fn capture<R: CommandRunner>(runner: &R) -> Result<GnomeProxySnapshot> {
    Ok(GnomeProxySnapshot {
        mode: get(runner, "org.gnome.system.proxy", "mode")?,
        http_host: get(runner, "org.gnome.system.proxy.http", "host")?,
        http_port: get(runner, "org.gnome.system.proxy.http", "port")?,
        https_host: get(runner, "org.gnome.system.proxy.https", "host")?,
        https_port: get(runner, "org.gnome.system.proxy.https", "port")?,
        autoconfig_url: get(runner, "org.gnome.system.proxy", "autoconfig-url")?,
        socks_host: get(runner, "org.gnome.system.proxy.socks", "host")?,
        socks_port: get(runner, "org.gnome.system.proxy.socks", "port")?,
        ignore_hosts: get_raw(runner, "org.gnome.system.proxy", "ignore-hosts")?,
    })
}

fn value_matches(key: &str, actual: &str, expected: &str) -> bool {
    match key {
        "port" => actual.trim() == expected.trim(),
        "ignore-hosts" => same_values(parse_gvariant_list(actual), parse_gvariant_list(expected)),
        _ => parse_gvariant_string(actual) == parse_gvariant_string(expected),
    }
}

pub fn apply<R: CommandRunner>(
    runner: &R,
    target: &SystemProxyTarget,
) -> Result<GnomeProxySnapshot> {
    let SystemProxyTarget::Manual { server, bypass } = target;
    let (host, port) = split_host_port(server)?;
    let port = port.to_string();
    let entries = vec![
        (
            "org.gnome.system.proxy.http",
            "host",
            gvariant_string(&host),
        ),
        ("org.gnome.system.proxy.http", "port", port.clone()),
        (
            "org.gnome.system.proxy.https",
            "host",
            gvariant_string(&host),
        ),
        ("org.gnome.system.proxy.https", "port", port.clone()),
        (
            "org.gnome.system.proxy.socks",
            "host",
            gvariant_string(&host),
        ),
        ("org.gnome.system.proxy.socks", "port", port),
        (
            "org.gnome.system.proxy",
            "ignore-hosts",
            gnome_ignore_hosts(bypass),
        ),
        ("org.gnome.system.proxy", "mode", "'manual'".to_owned()),
    ];
    for (schema, key, value) in &entries {
        set(runner, schema, key, value)?;
    }
    let after = capture(runner)?;
    ensure!(
        snapshot_matches_target(target, &after),
        "系统代理写入后校验失败"
    );
    Ok(after)
}

pub fn restore<R: CommandRunner>(runner: &R, snapshot: &GnomeProxySnapshot) -> Result<()> {
    let entries = vec![
        (
            "org.gnome.system.proxy.http",
            "host",
            gvariant_string(&snapshot.http_host),
        ),
        (
            "org.gnome.system.proxy.http",
            "port",
            snapshot.http_port.clone(),
        ),
        (
            "org.gnome.system.proxy.https",
            "host",
            gvariant_string(&snapshot.https_host),
        ),
        (
            "org.gnome.system.proxy.https",
            "port",
            snapshot.https_port.clone(),
        ),
        (
            "org.gnome.system.proxy.socks",
            "host",
            gvariant_string(&snapshot.socks_host),
        ),
        (
            "org.gnome.system.proxy.socks",
            "port",
            snapshot.socks_port.clone(),
        ),
        (
            "org.gnome.system.proxy",
            "autoconfig-url",
            gvariant_string(&snapshot.autoconfig_url),
        ),
        (
            "org.gnome.system.proxy",
            "ignore-hosts",
            snapshot.ignore_hosts.clone(),
        ),
        (
            "org.gnome.system.proxy",
            "mode",
            gvariant_string(&snapshot.mode),
        ),
    ];
    let mut first_error = None;
    for (schema, key, value) in &entries {
        if let Err(err) = set(runner, schema, key, value) {
            if first_error.is_none() {
                first_error = Some(err);
            }
        }
    }
    if let Some(err) = first_error {
        return Err(err);
    }
    for (schema, key, value) in &entries {
        let actual = get_raw(runner, schema, key)?;
        ensure!(
            value_matches(key, &actual, value),
            "GNOME {schema} {key} 未恢复为 {value}，实际为 {actual}"
        );
    }
    Ok(())
}

pub fn snapshot_matches_target(target: &SystemProxyTarget, snapshot: &GnomeProxySnapshot) -> bool {
    let SystemProxyTarget::Manual { server, bypass } = target;
    let Ok((host, port)) = split_host_port(server) else {
        return false;
    };
    let port = port.to_string();
    snapshot.mode == "manual"
        && host_equal(&snapshot.http_host, &host)
        && port_equal(&snapshot.http_port, &port)
        && host_equal(&snapshot.https_host, &host)
        && port_equal(&snapshot.https_port, &port)
        && host_equal(&snapshot.socks_host, &host)
        && port_equal(&snapshot.socks_port, &port)
        && same_values(
            parse_gvariant_list(&snapshot.ignore_hosts),
            gnome_ignore_host_entries(bypass),
        )
}

/// Whether `current` is a valid intermediate or final GNOME state while
/// transitioning from `base` to `target` (for write-ahead crash recovery).
pub fn snapshot_matches_pending(
    base: &GnomeProxySnapshot,
    target: &SystemProxyTarget,
    current: &GnomeProxySnapshot,
) -> bool {
    let SystemProxyTarget::Manual { server, bypass } = target;
    let Ok((host, port)) = split_host_port(server) else {
        return false;
    };
    let port = port.to_string();
    let desired_ignore = gnome_ignore_host_entries(bypass);
    let cur_ignore = parse_gvariant_list(&current.ignore_hosts);
    let base_ignore = parse_gvariant_list(&base.ignore_hosts);
    (current.mode == base.mode || current.mode == "manual")
        && (host_equal(&current.http_host, &base.http_host)
            || host_equal(&current.http_host, &host))
        && (port_equal(&current.http_port, &base.http_port)
            || port_equal(&current.http_port, &port))
        && (host_equal(&current.https_host, &base.https_host)
            || host_equal(&current.https_host, &host))
        && (port_equal(&current.https_port, &base.https_port)
            || port_equal(&current.https_port, &port))
        && (host_equal(&current.socks_host, &base.socks_host)
            || host_equal(&current.socks_host, &host))
        && (port_equal(&current.socks_port, &base.socks_port)
            || port_equal(&current.socks_port, &port))
        && current.autoconfig_url == base.autoconfig_url
        && (same_values(cur_ignore.iter(), base_ignore.iter())
            || same_values(cur_ignore.iter(), desired_ignore.iter()))
}
