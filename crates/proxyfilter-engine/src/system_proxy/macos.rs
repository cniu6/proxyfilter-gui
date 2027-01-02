use super::*;

/// One network service's exact proxy state, including the bypass domains.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ServiceProxySnapshot {
    pub service: String,
    pub web_enabled: bool,
    pub web_server: String,
    pub web_port: String,
    pub secure_enabled: bool,
    pub secure_server: String,
    pub secure_port: String,
    pub socks_enabled: bool,
    pub socks_server: String,
    pub socks_port: String,
    pub bypass: Vec<String>,
    pub pac_enabled: bool,
    pub pac_url: String,
}

fn ns<R: CommandRunner>(runner: &R, args: &[&str]) -> Result<String> {
    let out = invoke(runner, "networksetup", args)?;
    ensure!(
        out.success,
        "networksetup {:?} 返回错误: {}",
        args,
        out.stderr.trim()
    );
    Ok(out.stdout)
}

fn active_services<R: CommandRunner>(runner: &R) -> Result<Vec<String>> {
    let raw = ns(runner, &["-listallnetworkservices"])?;
    let mut lines: Vec<&str> = trim_lines(&raw).collect();
    if lines
        .first()
        .is_some_and(|line| line.to_ascii_lowercase().contains("denotes"))
    {
        lines.remove(0);
    }
    let mut services = Vec::new();
    for line in lines {
        if !line.starts_with('*') {
            push_unique(&mut services, line.to_owned());
        }
    }
    services.sort_unstable();
    Ok(services)
}

fn field(raw: &str, prefix: &str) -> String {
    raw.lines()
        .find_map(|line| line.strip_prefix(prefix))
        .map(str::trim)
        .unwrap_or("")
        .to_owned()
}

fn parse_bypass(raw: &str) -> Vec<String> {
    let mut domains = Vec::new();
    for line in trim_lines(raw) {
        if line.starts_with("There aren't any") || line.eq_ignore_ascii_case("Empty") {
            continue;
        }
        push_unique(&mut domains, line.to_owned());
    }
    domains
}

fn read_service<R: CommandRunner>(runner: &R, service: &str) -> Result<ServiceProxySnapshot> {
    let web = ns(runner, &["-getwebproxy", service])?;
    let secure = ns(runner, &["-getsecurewebproxy", service])?;
    let socks = ns(runner, &["-getsocksfirewallproxy", service])?;
    let pac = ns(runner, &["-getautoproxyurl", service])?;
    let bypass = ns(runner, &["-getproxybypassdomains", service])?;
    for raw in [&web, &secure, &socks, &pac] {
        let enabled = field(raw, "Enabled:");
        ensure!(
            enabled.eq_ignore_ascii_case("yes") || enabled.eq_ignore_ascii_case("no"),
            "无法读取系统代理开关"
        );
    }
    for raw in [&web, &secure, &socks] {
        ensure!(
            raw.lines().any(|line| line.starts_with("Server:"))
                && field(raw, "Port:").parse::<u16>().is_ok(),
            "无法读取系统代理地址"
        );
        // networksetup cannot restore an authenticated proxy without credentials.
        ensure!(
            matches!(
                field(raw, "Authenticated Proxy Enabled:").as_str(),
                "" | "0" | "No"
            ),
            "无法无损备份需要认证的代理"
        );
    }
    Ok(ServiceProxySnapshot {
        service: service.to_owned(),
        web_enabled: field(&web, "Enabled:").eq_ignore_ascii_case("yes"),
        web_server: field(&web, "Server:"),
        web_port: field(&web, "Port:"),
        secure_enabled: field(&secure, "Enabled:").eq_ignore_ascii_case("yes"),
        secure_server: field(&secure, "Server:"),
        secure_port: field(&secure, "Port:"),
        socks_enabled: field(&socks, "Enabled:").eq_ignore_ascii_case("yes"),
        socks_server: field(&socks, "Server:"),
        socks_port: field(&socks, "Port:"),
        bypass: parse_bypass(&bypass),
        pac_enabled: field(&pac, "Enabled:").eq_ignore_ascii_case("yes"),
        pac_url: field(&pac, "URL:"),
    })
}

/// Capture every enabled network service from the same enumeration.
pub fn capture<R: CommandRunner>(runner: &R) -> Result<Vec<ServiceProxySnapshot>> {
    let services = active_services(runner)?;
    let mut snapshots = Vec::with_capacity(services.len());
    for service in services {
        snapshots.push(read_service(runner, &service)?);
    }
    Ok(snapshots)
}

fn active_server(service: &ServiceProxySnapshot) -> Option<String> {
    for (enabled, server, port) in [
        (
            service.web_enabled,
            service.web_server.as_str(),
            service.web_port.as_str(),
        ),
        (
            service.secure_enabled,
            service.secure_server.as_str(),
            service.secure_port.as_str(),
        ),
        (
            service.socks_enabled,
            service.socks_server.as_str(),
            service.socks_port.as_str(),
        ),
    ] {
        if enabled && !server.is_empty() {
            if let Ok(port) = port.parse::<u16>() {
                if port != 0 {
                    return Some(format_server(server, port));
                }
            }
        }
    }
    None
}

pub fn read_status<R: CommandRunner>(runner: &R) -> Result<SystemProxyStatus> {
    let services = capture(runner)?;
    let mut status = SystemProxyStatus {
        platform_note: "macOS networksetup".to_owned(),
        ..Default::default()
    };
    for service in &services {
        if status.server.is_none() {
            if let Some(server) = active_server(service) {
                status.enabled = true;
                status.server = Some(server);
            }
        }
        if status.bypass.is_none() && !service.bypass.is_empty() {
            status.bypass = Some(service.bypass.join(";"));
        }
        if status.pac_url.is_none() && service.pac_enabled && !service.pac_url.is_empty() {
            status.pac_url = Some(service.pac_url.clone());
        }
    }
    Ok(status)
}

fn service_names(snapshots: &[ServiceProxySnapshot]) -> BTreeSet<String> {
    snapshots
        .iter()
        .map(|service| service.service.clone())
        .collect()
}

fn bypass_args(domains: &[String]) -> Vec<&str> {
    if domains.is_empty() {
        vec!["Empty"]
    } else {
        domains.iter().map(String::as_str).collect()
    }
}

/// Write all three proxy families and the bypass list to every captured service.
pub fn apply<R: CommandRunner>(
    runner: &R,
    target: &SystemProxyTarget,
    before: &[ServiceProxySnapshot],
) -> Result<Vec<ServiceProxySnapshot>> {
    let SystemProxyTarget::Manual { server, bypass } = target;
    let (host, port) = split_host_port(server)?;
    let port = port.to_string();
    let domains = macos_bypass_domains(bypass);
    ensure!(!before.is_empty(), "未找到可用的 macOS 网络服务");
    for service in before {
        let name = service.service.as_str();
        let mut bypass_call = vec!["-setproxybypassdomains", name];
        bypass_call.extend(bypass_args(&domains));
        ns(runner, &["-setautoproxystate", name, "off"])?;
        ns(runner, &["-setwebproxy", name, &host, &port])?;
        ns(runner, &["-setsecurewebproxy", name, &host, &port])?;
        ns(runner, &["-setsocksfirewallproxy", name, &host, &port])?;
        ns(runner, &bypass_call)?;
        ns(runner, &["-setwebproxystate", name, "on"])?;
        ns(runner, &["-setsecurewebproxystate", name, "on"])?;
        ns(runner, &["-setsocksfirewallproxystate", name, "on"])?;
    }
    let after = capture(runner)?;
    ensure!(
        service_names(before) == service_names(&after),
        "写入后 macOS 网络服务列表发生变化"
    );
    ensure!(
        snapshot_matches_target(target, &after),
        "写入后读回的 macOS 代理与目标不一致"
    );
    Ok(after)
}

fn state(enabled: bool) -> &'static str {
    if enabled {
        "on"
    } else {
        "off"
    }
}

fn server_args<'a>(server: &'a str, port: &'a str) -> (&'a str, &'a str) {
    let server = if server.is_empty() { "" } else { server };
    let port = if port.is_empty() || port == "0" {
        "0"
    } else {
        port
    };
    (server, port)
}

/// Restore every key of each captured service that still exists on the host,
/// skipping unplugged/removed services and ignoring newly added ones.
pub fn restore<R: CommandRunner>(runner: &R, snapshot: &[ServiceProxySnapshot]) -> Result<()> {
    if snapshot.is_empty() {
        return Ok(());
    }
    let live_names: BTreeSet<String> = active_services(runner)?.into_iter().collect();
    let targets: Vec<&ServiceProxySnapshot> = snapshot
        .iter()
        .filter(|service| live_names.contains(&service.service))
        .collect();
    if targets.is_empty() {
        return Ok(());
    }
    let mut first_error = None;
    let mut attempt = |args: &[&str]| {
        if let Err(err) = ns(runner, args) {
            if first_error.is_none() {
                first_error = Some(err);
            }
        }
    };
    for service in &targets {
        let name = service.service.as_str();
        let (web_server, web_port) = server_args(&service.web_server, &service.web_port);
        let (secure_server, secure_port) =
            server_args(&service.secure_server, &service.secure_port);
        let (socks_server, socks_port) = server_args(&service.socks_server, &service.socks_port);
        let mut bypass_call = vec!["-setproxybypassdomains", name];
        bypass_call.extend(bypass_args(&service.bypass));
        attempt(&["-setwebproxy", name, web_server, web_port]);
        attempt(&["-setwebproxystate", name, state(service.web_enabled)]);
        attempt(&["-setsecurewebproxy", name, secure_server, secure_port]);
        attempt(&[
            "-setsecurewebproxystate",
            name,
            state(service.secure_enabled),
        ]);
        attempt(&["-setsocksfirewallproxy", name, socks_server, socks_port]);
        attempt(&[
            "-setsocksfirewallproxystate",
            name,
            state(service.socks_enabled),
        ]);
        attempt(&bypass_call);
        attempt(&["-setautoproxystate", name, state(service.pac_enabled)]);
    }
    if let Some(err) = first_error {
        return Err(err);
    }
    let after = capture(runner)?;
    for expected in &targets {
        let Some(current) = after
            .iter()
            .find(|service| service.service == expected.service)
        else {
            // Service disappeared between restore writes and readback; ignore it.
            continue;
        };
        ensure!(
            service_matches(expected, current),
            "网络服务 {} 的代理设置未完全恢复",
            expected.service
        );
    }
    Ok(())
}

/// Per-service restore decision for macOS where interfaces can be hot-plugged
/// or removed independently.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MacosRestorePlan {
    AlreadyOriginal,
    LeftAlone,
    Unverifiable,
    Restore(Vec<ServiceProxySnapshot>),
}

/// Decide per service name which live macOS services still hold our proxy and
/// should be restored to their `original` configuration.
pub fn plan_restore(
    original: &[ServiceProxySnapshot],
    written: Option<&[ServiceProxySnapshot]>,
    pending_target: Option<&SystemProxyTarget>,
    current: &[ServiceProxySnapshot],
) -> MacosRestorePlan {
    let mut to_restore = Vec::new();
    let mut any_left_alone = false;
    let mut any_unverifiable = false;

    for orig in original {
        let Some(cur) = current.iter().find(|s| s.service == orig.service) else {
            // Unplugged/removed service: ignore it.
            continue;
        };
        if service_matches(orig, cur) {
            continue;
        }
        if written.is_none() && pending_target.is_none() {
            any_unverifiable = true;
            continue;
        }
        let written_svc = written.and_then(|list| list.iter().find(|s| s.service == orig.service));
        let owned = match (written_svc, pending_target) {
            (Some(w), None) => service_matches(w, cur),
            (Some(w), Some(target)) => {
                service_matches(w, cur) || service_matches_pending(w, target, cur)
            }
            (None, Some(target)) => service_matches_pending(orig, target, cur),
            (None, None) => false,
        };
        if owned {
            to_restore.push(orig.clone());
        } else {
            any_left_alone = true;
        }
    }

    if !to_restore.is_empty() {
        MacosRestorePlan::Restore(to_restore)
    } else if any_unverifiable {
        MacosRestorePlan::Unverifiable
    } else if any_left_alone {
        MacosRestorePlan::LeftAlone
    } else {
        MacosRestorePlan::AlreadyOriginal
    }
}

/// True when every previously written service that still exists in `current`
/// still matches what we wrote (unplugged or newly added services are ignored).
pub fn still_owns_live_services(
    written: &[ServiceProxySnapshot],
    current: &[ServiceProxySnapshot],
) -> bool {
    written.iter().all(|w| {
        current
            .iter()
            .find(|s| s.service == w.service)
            .is_none_or(|cur| service_matches(w, cur))
    })
}

/// Keep existing first-backup entries intact while recording the pre-apply
/// state of any newly connected macOS network service.
pub fn merge_new_originals(
    original: &mut Vec<ServiceProxySnapshot>,
    before: &[ServiceProxySnapshot],
) {
    for svc in before {
        if !original
            .iter()
            .any(|existing| existing.service == svc.service)
        {
            original.push(svc.clone());
        }
    }
    original.sort_unstable_by(|a, b| a.service.cmp(&b.service));
}

/// Keep only the services named in `names` (prevents adopting externally
/// modified services on partial restore failure).
pub fn filter_services(
    services: &[ServiceProxySnapshot],
    names: &BTreeSet<String>,
) -> Vec<ServiceProxySnapshot> {
    services
        .iter()
        .filter(|svc| names.contains(&svc.service))
        .cloned()
        .collect()
}

/// Whether `current` is a valid intermediate or final state for one service
/// transitioning from `base` to `target`.
pub fn service_matches_pending(
    base: &ServiceProxySnapshot,
    target: &SystemProxyTarget,
    current: &ServiceProxySnapshot,
) -> bool {
    let SystemProxyTarget::Manual { server, bypass } = target;
    let Ok((host, port)) = split_host_port(server) else {
        return false;
    };
    let port = port.to_string();
    let domains = macos_bypass_domains(bypass);
    (current.web_enabled == base.web_enabled || current.web_enabled)
        && (host_equal(&current.web_server, &base.web_server)
            || host_equal(&current.web_server, &host))
        && (port_equal(&current.web_port, &base.web_port) || port_equal(&current.web_port, &port))
        && (current.secure_enabled == base.secure_enabled || current.secure_enabled)
        && (host_equal(&current.secure_server, &base.secure_server)
            || host_equal(&current.secure_server, &host))
        && (port_equal(&current.secure_port, &base.secure_port)
            || port_equal(&current.secure_port, &port))
        && (current.socks_enabled == base.socks_enabled || current.socks_enabled)
        && (host_equal(&current.socks_server, &base.socks_server)
            || host_equal(&current.socks_server, &host))
        && (port_equal(&current.socks_port, &base.socks_port)
            || port_equal(&current.socks_port, &port))
        && (same_values(current.bypass.iter(), base.bypass.iter())
            || same_values(current.bypass.iter(), domains.iter()))
        && (current.pac_enabled == base.pac_enabled || !current.pac_enabled)
        && current.pac_url == base.pac_url
}

fn service_matches(expected: &ServiceProxySnapshot, current: &ServiceProxySnapshot) -> bool {
    expected.web_enabled == current.web_enabled
        && host_equal(&expected.web_server, &current.web_server)
        && port_equal(&expected.web_port, &current.web_port)
        && expected.secure_enabled == current.secure_enabled
        && host_equal(&expected.secure_server, &current.secure_server)
        && port_equal(&expected.secure_port, &current.secure_port)
        && expected.socks_enabled == current.socks_enabled
        && host_equal(&expected.socks_server, &current.socks_server)
        && port_equal(&expected.socks_port, &current.socks_port)
        && same_values(expected.bypass.iter(), current.bypass.iter())
        && expected.pac_enabled == current.pac_enabled
        && expected.pac_url == current.pac_url
}

/// Whether the post-write snapshot really contains the requested manual proxy.
pub fn snapshot_matches_target(
    target: &SystemProxyTarget,
    services: &[ServiceProxySnapshot],
) -> bool {
    let SystemProxyTarget::Manual { server, bypass } = target;
    let Ok((host, port)) = split_host_port(server) else {
        return false;
    };
    let port = port.to_string();
    let domains = macos_bypass_domains(bypass);
    !services.is_empty()
        && services.iter().all(|service| {
            service.web_enabled
                && service.secure_enabled
                && service.socks_enabled
                && !service.pac_enabled
                && host_equal(&service.web_server, &host)
                && port_equal(&service.web_port, &port)
                && host_equal(&service.secure_server, &host)
                && port_equal(&service.secure_port, &port)
                && host_equal(&service.socks_server, &host)
                && port_equal(&service.socks_port, &port)
                && same_values(service.bypass.iter(), domains.iter())
        })
}

#[cfg(all(test, target_os = "macos"))]
mod macos_tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    #[derive(Default)]
    struct Runner {
        services: Vec<String>,
        state: RefCell<HashMap<String, macos::ServiceProxySnapshot>>,
    }

    impl Runner {
        fn new() -> Self {
            let services = vec!["Wi-Fi".to_owned(), "Thunderbolt".to_owned()];
            let mut state = HashMap::new();
            for service in &services {
                state.insert(
                    service.clone(),
                    macos::ServiceProxySnapshot {
                        service: service.clone(),
                        web_port: "0".into(),
                        secure_port: "0".into(),
                        socks_port: "0".into(),
                        bypass: vec!["localhost".into()],
                        pac_enabled: true,
                        pac_url: "http://old.pac".into(),
                        ..Default::default()
                    },
                );
            }
            Self {
                services,
                state: RefCell::new(state),
            }
        }
    }

    impl CommandRunner for Runner {
        fn run(&self, program: &str, args: &[String]) -> Result<CommandOutput> {
            ensure!(program == "networksetup", "unexpected program {program}");
            let arg = |i: usize| args.get(i).map(String::as_str).unwrap_or("");
            let mut state = self.state.borrow_mut();
            match arg(0) {
                "-listallnetworkservices" => Ok(CommandOutput::ok(format!(
                    "An asterisk (*) denotes that a network service is disabled.\n{}\n",
                    self.services.join("\n")
                ))),
                "-getwebproxy" | "-getsecurewebproxy" | "-getsocksfirewallproxy" => {
                    let svc = state.get(arg(1)).context("unknown service")?;
                    let (on, server, port) = match arg(0) {
                        "-getwebproxy" => (svc.web_enabled, &svc.web_server, &svc.web_port),
                        "-getsecurewebproxy" => {
                            (svc.secure_enabled, &svc.secure_server, &svc.secure_port)
                        }
                        _ => (svc.socks_enabled, &svc.socks_server, &svc.socks_port),
                    };
                    Ok(CommandOutput::ok(format!(
                        "Enabled: {}\nServer: {}\nPort: {}\n",
                        if on { "Yes" } else { "No" },
                        server,
                        port
                    )))
                }
                "-getautoproxyurl" => {
                    let svc = state.get(arg(1)).context("unknown service")?;
                    Ok(CommandOutput::ok(format!(
                        "Enabled: {}\nURL: {}\n",
                        if svc.pac_enabled { "Yes" } else { "No" },
                        svc.pac_url
                    )))
                }
                "-getproxybypassdomains" => {
                    let svc = state.get(arg(1)).context("unknown service")?;
                    Ok(CommandOutput::ok(format!("{}\n", svc.bypass.join("\n"))))
                }
                "-setwebproxy" | "-setsecurewebproxy" | "-setsocksfirewallproxy" => {
                    let svc = state.get_mut(arg(1)).context("unknown service")?;
                    let (server, port) = (arg(2).to_owned(), arg(3).to_owned());
                    match arg(0) {
                        "-setwebproxy" => {
                            svc.web_server = server;
                            svc.web_port = port;
                        }
                        "-setsecurewebproxy" => {
                            svc.secure_server = server;
                            svc.secure_port = port;
                        }
                        _ => {
                            svc.socks_server = server;
                            svc.socks_port = port;
                        }
                    }
                    Ok(CommandOutput::ok(""))
                }
                "-setwebproxystate" | "-setsecurewebproxystate" | "-setsocksfirewallproxystate" => {
                    let svc = state.get_mut(arg(1)).context("unknown service")?;
                    let on = arg(2) == "on";
                    match arg(0) {
                        "-setwebproxystate" => svc.web_enabled = on,
                        "-setsecurewebproxystate" => svc.secure_enabled = on,
                        _ => svc.socks_enabled = on,
                    }
                    Ok(CommandOutput::ok(""))
                }
                "-setautoproxystate" => {
                    state
                        .get_mut(arg(1))
                        .context("unknown service")?
                        .pac_enabled = arg(2) == "on";
                    Ok(CommandOutput::ok(""))
                }
                "-setproxybypassdomains" => {
                    let svc = state.get_mut(arg(1)).context("unknown service")?;
                    svc.bypass = args[2..].to_vec();
                    Ok(CommandOutput::ok(""))
                }
                other => bail!("unexpected networksetup command {other}"),
            }
        }
    }

    #[test]
    fn applies_all_services_and_restores_pac_and_bypass() {
        let runner = Runner::new();
        let before = macos::capture(&runner).unwrap();
        let target = SystemProxyTarget::Manual {
            server: "[::1]:17890".into(),
            bypass: "localhost;127.*".into(),
        };
        macos::apply(&runner, &target, &before).unwrap();
        let after = macos::capture(&runner).unwrap();
        assert!(macos::snapshot_matches_target(&target, &after));
        assert!(after.iter().all(|service| !service.pac_enabled));
        macos::restore(&runner, &before).unwrap();
        assert_eq!(macos::capture(&runner).unwrap(), before);
    }

    #[test]
    fn partial_failure_is_reported_and_other_services_are_still_restored() {
        struct Failing {
            inner: Runner,
        }
        impl CommandRunner for Failing {
            fn run(&self, program: &str, args: &[String]) -> Result<CommandOutput> {
                if args
                    .windows(3)
                    .any(|w| w[0] == "-setwebproxy" && w[1] == "Thunderbolt")
                {
                    return Ok(CommandOutput::failed("denied"));
                }
                self.inner.run(program, args)
            }
        }

        let runner = Failing {
            inner: Runner::new(),
        };
        let before = macos::capture(&runner).unwrap();
        let target = SystemProxyTarget::Manual {
            server: "[::1]:17890".into(),
            bypass: String::new(),
        };
        assert!(macos::apply(&runner, &target, &before).is_err());
        assert!(macos::restore(&runner, &before).is_err());
    }
}

#[cfg(test)]
mod plan_tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    fn svc(name: &str, enabled: bool, server: &str, port: &str) -> ServiceProxySnapshot {
        ServiceProxySnapshot {
            service: name.to_owned(),
            web_enabled: enabled,
            web_server: server.to_owned(),
            web_port: port.to_owned(),
            secure_enabled: enabled,
            secure_server: server.to_owned(),
            secure_port: port.to_owned(),
            socks_enabled: enabled,
            socks_server: server.to_owned(),
            socks_port: port.to_owned(),
            bypass: vec!["localhost".into()],
            pac_enabled: false,
            pac_url: String::new(),
        }
    }

    #[test]
    fn per_service_plan_ignores_unplugged_added_and_externally_edited_services() {
        let orig_wifi = svc("Wi-Fi", false, "", "0");
        let orig_tb = svc("Thunderbolt", false, "", "0");
        let orig_eth = svc("Ethernet", false, "", "0");
        let ours_wifi = svc("Wi-Fi", true, "127.0.0.1", "17890");
        let ours_tb = svc("Thunderbolt", true, "127.0.0.1", "17890");
        let ours_eth = svc("Ethernet", true, "127.0.0.1", "17890");
        let other_eth = svc("Ethernet", true, "10.0.0.1", "8080");
        let new_usb = svc("USB LAN", false, "", "0");

        let original = vec![orig_eth.clone(), orig_tb.clone(), orig_wifi.clone()];
        let written = vec![ours_eth.clone(), ours_tb.clone(), ours_wifi.clone()];
        // Thunderbolt unplugged, USB LAN plugged in, Ethernet changed externally, Wi-Fi still ours.
        let current = vec![other_eth.clone(), new_usb.clone(), ours_wifi.clone()];

        assert_eq!(
            plan_restore(&original, Some(&written), None, &current),
            MacosRestorePlan::Restore(vec![orig_wifi.clone()])
        );
        assert!(!still_owns_live_services(&written, &current));
        assert!(still_owns_live_services(
            &[ours_tb, ours_wifi.clone()],
            &[new_usb.clone(), ours_wifi]
        ));

        let mut merged = vec![orig_wifi.clone()];
        merge_new_originals(&mut merged, &[new_usb.clone(), orig_wifi]);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].service, "USB LAN");
        assert_eq!(merged[1].service, "Wi-Fi");

        let keep = BTreeSet::from(["Wi-Fi".to_owned()]);
        let filtered = filter_services(&current, &keep);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].service, "Wi-Fi");
    }

    #[test]
    fn per_service_plan_recognizes_pending_wal_partial_apply() {
        let orig_wifi = svc("Wi-Fi", false, "", "0");
        let mut partial_wifi = orig_wifi.clone();
        partial_wifi.web_enabled = true;
        partial_wifi.web_server = "127.0.0.1".into();
        partial_wifi.web_port = "17890".into();

        let target = SystemProxyTarget::Manual {
            server: "127.0.0.1:17890".into(),
            bypass: "localhost".into(),
        };
        assert_eq!(
            plan_restore(
                std::slice::from_ref(&orig_wifi),
                None,
                Some(&target),
                &[partial_wifi]
            ),
            MacosRestorePlan::Restore(vec![orig_wifi.clone()])
        );

        let foreign_wifi = svc("Wi-Fi", true, "10.0.0.9", "3128");
        assert_eq!(
            plan_restore(
                std::slice::from_ref(&orig_wifi),
                None,
                Some(&target),
                &[foreign_wifi]
            ),
            MacosRestorePlan::LeftAlone
        );
    }

    #[test]
    fn restore_skips_unplugged_services_and_restores_remaining_ones() {
        struct HotplugRunner {
            live: RefCell<Vec<String>>,
            state: RefCell<HashMap<String, ServiceProxySnapshot>>,
        }

        impl CommandRunner for HotplugRunner {
            fn run(&self, program: &str, args: &[String]) -> Result<CommandOutput> {
                ensure!(program == "networksetup", "unexpected {program}");
                let arg = |i: usize| args.get(i).map(String::as_str).unwrap_or("");
                let mut state = self.state.borrow_mut();
                match arg(0) {
                    "-listallnetworkservices" => Ok(CommandOutput::ok(format!(
                        "An asterisk (*) denotes that a network service is disabled.\n{}\n",
                        self.live.borrow().join("\n")
                    ))),
                    "-getwebproxy" | "-getsecurewebproxy" | "-getsocksfirewallproxy" => {
                        let s = state.get(arg(1)).context("missing service")?;
                        let (on, host, port) = match arg(0) {
                            "-getwebproxy" => (s.web_enabled, &s.web_server, &s.web_port),
                            "-getsecurewebproxy" => {
                                (s.secure_enabled, &s.secure_server, &s.secure_port)
                            }
                            _ => (s.socks_enabled, &s.socks_server, &s.socks_port),
                        };
                        Ok(CommandOutput::ok(format!(
                            "Enabled: {}\nServer: {}\nPort: {}\n",
                            if on { "Yes" } else { "No" },
                            host,
                            port
                        )))
                    }
                    "-getautoproxyurl" => {
                        let s = state.get(arg(1)).context("missing service")?;
                        Ok(CommandOutput::ok(format!(
                            "Enabled: {}\nURL: {}\n",
                            if s.pac_enabled { "Yes" } else { "No" },
                            s.pac_url
                        )))
                    }
                    "-getproxybypassdomains" => {
                        let s = state.get(arg(1)).context("missing service")?;
                        Ok(CommandOutput::ok(format!("{}\n", s.bypass.join("\n"))))
                    }
                    "-setwebproxy" | "-setsecurewebproxy" | "-setsocksfirewallproxy" => {
                        let s = state.get_mut(arg(1)).context("missing service")?;
                        match arg(0) {
                            "-setwebproxy" => {
                                s.web_server = arg(2).to_owned();
                                s.web_port = arg(3).to_owned();
                            }
                            "-setsecurewebproxy" => {
                                s.secure_server = arg(2).to_owned();
                                s.secure_port = arg(3).to_owned();
                            }
                            _ => {
                                s.socks_server = arg(2).to_owned();
                                s.socks_port = arg(3).to_owned();
                            }
                        }
                        Ok(CommandOutput::ok(""))
                    }
                    "-setwebproxystate"
                    | "-setsecurewebproxystate"
                    | "-setsocksfirewallproxystate" => {
                        let s = state.get_mut(arg(1)).context("missing service")?;
                        let on = arg(2) == "on";
                        match arg(0) {
                            "-setwebproxystate" => s.web_enabled = on,
                            "-setsecurewebproxystate" => s.secure_enabled = on,
                            _ => s.socks_enabled = on,
                        }
                        Ok(CommandOutput::ok(""))
                    }
                    "-setautoproxystate" => {
                        state
                            .get_mut(arg(1))
                            .context("missing service")?
                            .pac_enabled = arg(2) == "on";
                        Ok(CommandOutput::ok(""))
                    }
                    "-setproxybypassdomains" => {
                        let s = state.get_mut(arg(1)).context("missing service")?;
                        s.bypass = args[2..]
                            .iter()
                            .filter(|d| d.as_str() != "Empty")
                            .cloned()
                            .collect();
                        Ok(CommandOutput::ok(""))
                    }
                    other => bail!("unexpected {other}"),
                }
            }

            #[cfg(target_os = "linux")]
            fn find(&self, _: &[&str]) -> Option<String> {
                None
            }
        }

        let orig_wifi = svc("Wi-Fi", false, "", "0");
        let orig_tb = svc("Thunderbolt", false, "", "0");
        let ours_wifi = svc("Wi-Fi", true, "127.0.0.1", "17890");
        let new_usb = svc("USB LAN", true, "10.0.0.1", "9999");

        let mut map = HashMap::new();
        map.insert("Wi-Fi".to_owned(), ours_wifi);
        map.insert("USB LAN".to_owned(), new_usb.clone());
        let runner = HotplugRunner {
            live: RefCell::new(vec!["Wi-Fi".to_owned(), "USB LAN".to_owned()]),
            state: RefCell::new(map),
        };

        // Snapshot includes unplugged Thunderbolt; live host also has new USB LAN.
        restore(&runner, &[orig_tb, orig_wifi.clone()]).unwrap();
        let after = capture(&runner).unwrap();
        assert_eq!(after.len(), 2);
        assert!(service_matches(
            &orig_wifi,
            after.iter().find(|s| s.service == "Wi-Fi").unwrap()
        ));
        assert!(service_matches(
            &new_usb,
            after.iter().find(|s| s.service == "USB LAN").unwrap()
        ));
    }
}
