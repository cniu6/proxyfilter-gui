#[cfg(target_os = "linux")]
use super::*;

const FILE: &str = "kioslaverc";
const GROUP: &str = "Proxy Settings";
pub(crate) const KEYS: [&str; 7] = [
    "ProxyType",
    "httpProxy",
    "httpsProxy",
    "socksProxy",
    "NoProxyFor",
    "ReversedException",
    "Proxy Config Script",
];
const ABSENT: &str = "__proxyfilter_absent__";

/// Each written key with its previous value; `None` means the key was absent.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct KdeProxySnapshot {
    pub values: Vec<(String, Option<String>)>,
}

#[derive(Clone)]
struct Tools {
    reader: String,
    writer: String,
}

fn tools<R: CommandRunner>(runner: &R) -> Result<Tools> {
    if let (Some(reader), Some(writer)) = (
        runner.find(&["kreadconfig6"]),
        runner.find(&["kwriteconfig6"]),
    ) {
        return Ok(Tools { reader, writer });
    }
    if let (Some(reader), Some(writer)) = (
        runner.find(&["kreadconfig5"]),
        runner.find(&["kwriteconfig5"]),
    ) {
        return Ok(Tools { reader, writer });
    }
    bail!("找不到成对的 kreadconfig / kwriteconfig，无法读写 KDE 代理设置")
}

fn read<R: CommandRunner>(runner: &R, tools: &Tools, key: &str) -> Result<Option<String>> {
    let out = invoke(
        runner,
        &tools.reader,
        &[
            "--file",
            FILE,
            "--group",
            GROUP,
            "--key",
            key,
            "--default",
            ABSENT,
        ],
    )?;
    ensure!(
        out.success,
        "{} 读取 {key} 失败: {}",
        tools.reader,
        out.stderr.trim()
    );
    let value = out.stdout.trim_end_matches(['\r', '\n']).to_owned();
    Ok((value != ABSENT).then_some(value))
}

fn write<R: CommandRunner>(
    runner: &R,
    tools: &Tools,
    key: &str,
    value: Option<&str>,
) -> Result<()> {
    let mut args = vec!["--file", FILE, "--group", GROUP, "--key", key];
    let delete = "--delete";
    match value {
        Some(value) => {
            // Stop QCommandLineParser option parsing so values starting with `-`
            // (e.g. `--delete` or `-foo`) are written literally.
            args.push("--");
            args.push(value);
        }
        None => args.push(delete),
    }
    let out = invoke(runner, &tools.writer, &args)?;
    ensure!(
        out.success,
        "{} 写入 {key} 失败: {}",
        tools.writer,
        out.stderr.trim()
    );
    Ok(())
}

fn notify<R: CommandRunner>(runner: &R) {
    let _ = invoke(
        runner,
        "dbus-send",
        &[
            "--type=signal",
            "/KIO/Scheduler",
            "org.kde.KIO.Scheduler.reparseSlaveConfiguration",
            "string:",
        ],
    );
}

/// KDE's own format: scheme, host, a space, then the port.
pub(crate) fn proxy_url(scheme: &str, host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("{scheme}://[{host}] {port}")
    } else {
        format!("{scheme}://{host} {port}")
    }
}

/// `http://127.0.0.1 7890` back to `127.0.0.1:7890`.
pub(crate) fn parse_proxy_url(raw: &str) -> Option<String> {
    let rest = raw.split_once("://").map_or(raw, |(_, rest)| rest).trim();
    if rest.is_empty() {
        return None;
    }
    if let Some((host, port)) = rest.rsplit_once(' ') {
        let host = host.trim();
        let port = port.trim();
        if host.is_empty() || port.is_empty() {
            return None;
        }
        if host.starts_with('[') && host.ends_with(']') {
            return Some(format!("{}:{}", host, port));
        }
        return Some(format_server(host, port.parse::<u16>().ok()?));
    }
    let plain = rest.trim_end_matches('/');
    (!plain.is_empty()).then(|| plain.to_owned())
}

fn desired_values(target: &SystemProxyTarget) -> Result<Vec<(String, Option<String>)>> {
    let SystemProxyTarget::Manual { server, bypass } = target;
    let (host, port) = split_host_port(server)?;
    let http = proxy_url("http", &host, port);
    let socks = proxy_url("socks", &host, port);
    Ok(vec![
        ("ProxyType".into(), Some("1".into())),
        ("httpProxy".into(), Some(http.clone())),
        ("httpsProxy".into(), Some(http)),
        ("socksProxy".into(), Some(socks)),
        ("NoProxyFor".into(), Some(bypass_hosts(bypass).join(","))),
        ("ReversedException".into(), Some("false".into())),
        ("Proxy Config Script".into(), Some(String::new())),
    ])
}

pub fn read_status<R: CommandRunner>(runner: &R) -> Result<SystemProxyStatus> {
    let tools = tools(runner)?;
    let kind = read(runner, &tools, "ProxyType")?.unwrap_or_default();
    let http = read(runner, &tools, "httpProxy")?.unwrap_or_default();
    let script = read(runner, &tools, "Proxy Config Script")?.unwrap_or_default();
    let bypass = read(runner, &tools, "NoProxyFor")?;
    Ok(SystemProxyStatus {
        enabled: kind == "1",
        server: (kind == "1").then(|| parse_proxy_url(&http)).flatten(),
        bypass: bypass.filter(|value| !value.is_empty()),
        pac_url: (kind == "2" && !script.is_empty()).then_some(script),
        platform_note: format!("Linux KDE kioslaverc (ProxyType={kind})"),
    })
}

pub fn capture<R: CommandRunner>(runner: &R) -> Result<KdeProxySnapshot> {
    let tools = tools(runner)?;
    let mut values = Vec::with_capacity(KEYS.len());
    for key in KEYS {
        values.push((key.to_owned(), read(runner, &tools, key)?));
    }
    Ok(KdeProxySnapshot { values })
}

pub fn apply<R: CommandRunner>(runner: &R, target: &SystemProxyTarget) -> Result<KdeProxySnapshot> {
    let tools = tools(runner)?;
    let desired = desired_values(target)?;
    // Write every managed key: stale PAC or exception lists would otherwise
    // survive the override and change how KDE interprets ProxyType.
    for (key, value) in &desired {
        write(runner, &tools, key, value.as_deref())?;
    }
    notify(runner);
    let after = capture(runner)?;
    ensure!(
        snapshot_matches_target(target, &after),
        "系统代理写入后校验失败"
    );
    Ok(after)
}

pub fn restore<R: CommandRunner>(runner: &R, snapshot: &KdeProxySnapshot) -> Result<()> {
    let tools = tools(runner)?;
    let mut first_error = None;
    for (key, value) in &snapshot.values {
        if let Err(err) = write(runner, &tools, key, value.as_deref()) {
            if first_error.is_none() {
                first_error = Some(err);
            }
        }
    }
    notify(runner);
    if let Some(err) = first_error {
        return Err(err);
    }
    for (key, value) in &snapshot.values {
        let actual = read(runner, &tools, key)?;
        ensure!(
            &actual == value,
            "KDE {key} 未恢复为 {value:?}，实际为 {actual:?}"
        );
    }
    Ok(())
}

fn value<'a>(snapshot: &'a KdeProxySnapshot, key: &str) -> Option<&'a str> {
    snapshot
        .values
        .iter()
        .find(|(name, _)| name == key)
        .and_then(|(_, value)| value.as_deref())
}

/// Whether any proxy key already names `target`.
pub(crate) fn points_at(target: &SystemProxyTarget, snapshot: &KdeProxySnapshot) -> bool {
    let Ok(desired) = desired_values(target) else {
        return false;
    };
    desired.iter().any(|(key, expected)| {
        matches!(key.as_str(), "httpProxy" | "httpsProxy" | "socksProxy")
            && value(snapshot, key) == expected.as_deref()
    })
}

pub fn snapshot_matches_target(target: &SystemProxyTarget, snapshot: &KdeProxySnapshot) -> bool {
    let Ok(desired) = desired_values(target) else {
        return false;
    };
    desired
        .iter()
        .all(|(key, expected)| value(snapshot, key) == expected.as_deref())
}
