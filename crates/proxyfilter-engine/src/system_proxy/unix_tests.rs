//! Memory-backed networksetup, GNOME and KDE regression tests.
use super::macos;
use super::*;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

fn call_key(program: &str, args: &[String]) -> String {
    let mut key = program.to_owned();
    for arg in args {
        key.push('|');
        key.push_str(arg);
    }
    key
}

#[derive(Default)]
struct MockRunner {
    services: Vec<String>,
    mac: RefCell<HashMap<String, macos::ServiceProxySnapshot>>,
    gsettings: RefCell<HashMap<(String, String), String>>,
    kde: RefCell<HashMap<String, Option<String>>>,
    failures: RefCell<HashSet<String>>,
    unsaved_gnome: RefCell<bool>,
    memory_backend: bool,
    calls: RefCell<Vec<String>>,
}

impl MockRunner {
    fn with_services(services: &[&str]) -> Self {
        let mut mac = HashMap::new();
        for service in services {
            mac.insert(
                (*service).to_owned(),
                macos::ServiceProxySnapshot {
                    service: (*service).to_owned(),
                    web_port: "0".into(),
                    secure_port: "0".into(),
                    socks_port: "0".into(),
                    ..Default::default()
                },
            );
        }
        Self {
            services: services.iter().map(|s| (*s).to_owned()).collect(),
            mac: RefCell::new(mac),
            ..Default::default()
        }
    }

    fn gnome() -> Self {
        let values = [
            ("org.gnome.system.proxy", "mode", "'none'"),
            ("org.gnome.system.proxy", "autoconfig-url", "''"),
            ("org.gnome.system.proxy", "ignore-hosts", "[]"),
            ("org.gnome.system.proxy.http", "host", "''"),
            ("org.gnome.system.proxy.http", "port", "8080"),
            ("org.gnome.system.proxy.https", "host", "''"),
            ("org.gnome.system.proxy.https", "port", "8080"),
            ("org.gnome.system.proxy.socks", "host", "''"),
            ("org.gnome.system.proxy.socks", "port", "8080"),
        ];
        Self {
            gsettings: RefCell::new(
                values
                    .iter()
                    .map(|(s, k, v)| ((s.to_string(), k.to_string()), v.to_string()))
                    .collect(),
            ),
            ..Default::default()
        }
    }

    fn kde() -> Self {
        let mut values = HashMap::new();
        for key in kde::KEYS {
            values.insert(key.to_owned(), Some(String::new()));
        }
        values.insert("ProxyType".into(), Some("0".into()));
        Self {
            kde: RefCell::new(values),
            ..Default::default()
        }
    }

    fn fail(&self, program: &str, args: &[&str]) {
        self.failures.borrow_mut().insert(call_key(
            program,
            &args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>(),
        ));
    }

    fn called(&self, program: &str, args: &[&str]) -> bool {
        let wanted = call_key(
            program,
            &args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>(),
        );
        self.calls.borrow().contains(&wanted)
    }
}

impl CommandRunner for MockRunner {
    fn run(&self, program: &str, args: &[String]) -> Result<CommandOutput> {
        let key = call_key(program, args);
        self.calls.borrow_mut().push(key.clone());
        if self.failures.borrow().contains(&key) {
            return Ok(CommandOutput::failed("模拟命令失败"));
        }
        if program == "networksetup" {
            return self.networksetup(args);
        }
        if program == "gsettings" {
            if self.memory_backend && args[0] == "set" {
                return Ok(CommandOutput {
                    stderr: "Using the 'memory' GSettings backend".into(),
                    ..CommandOutput::ok("")
                });
            }
            return self.gsettings(args);
        }
        if program == "kreadconfig6" || program == "kwriteconfig6" {
            return self.kconfig(program, args);
        }
        if program == "dbus-send" {
            return Ok(CommandOutput::ok(""));
        }
        bail!("模拟执行器不支持 {program}");
    }

    fn find(&self, names: &[&str]) -> Option<String> {
        names
            .iter()
            .find(|name| **name == "kreadconfig6" || **name == "kwriteconfig6")
            .map(|name| (*name).to_owned())
    }
}

impl MockRunner {
    fn networksetup(&self, args: &[String]) -> Result<CommandOutput> {
        let get_arg = |index: usize| args.get(index).map(String::as_str).unwrap_or("");
        let mut mac = self.mac.borrow_mut();
        match get_arg(0) {
            "-listallnetworkservices" => Ok(CommandOutput::ok(format!(
                "An asterisk (*) denotes that a network service is disabled.\n{}\n",
                self.services.join("\n")
            ))),
            "-getwebproxy" | "-getsecurewebproxy" | "-getsocksfirewallproxy" => {
                let svc = self
                    .services
                    .iter()
                    .find(|name| *name == get_arg(1))
                    .cloned()
                    .context("未知服务")?;
                let entry = mac.get(&svc).context("未知服务")?;
                let (enabled, server, port) = match get_arg(0) {
                    "-getwebproxy" => (entry.web_enabled, &entry.web_server, &entry.web_port),
                    "-getsecurewebproxy" => (
                        entry.secure_enabled,
                        &entry.secure_server,
                        &entry.secure_port,
                    ),
                    _ => (entry.socks_enabled, &entry.socks_server, &entry.socks_port),
                };
                Ok(CommandOutput::ok(format!(
                    "Enabled: {}\nServer: {}\nPort: {}\n",
                    if enabled { "Yes" } else { "No" },
                    server,
                    port
                )))
            }
            "-getproxybypassdomains" => {
                let entry = mac.get(get_arg(1)).context("未知服务")?;
                if entry.bypass.is_empty() {
                    Ok(CommandOutput::ok(
                        "There aren't any domains in the proxy bypass list.\n",
                    ))
                } else {
                    Ok(CommandOutput::ok(format!("{}\n", entry.bypass.join("\n"))))
                }
            }
            "-getautoproxyurl" => {
                let entry = mac.get(get_arg(1)).context("未知服务")?;
                Ok(CommandOutput::ok(format!(
                    "Enabled: {}\nURL: {}\n",
                    if entry.pac_enabled { "Yes" } else { "No" },
                    entry.pac_url
                )))
            }
            "-setwebproxy" | "-setsecurewebproxy" | "-setsocksfirewallproxy" => {
                let entry = mac.get_mut(get_arg(1)).context("未知服务")?;
                let (server, port) = (get_arg(2).to_owned(), get_arg(3).to_owned());
                match get_arg(0) {
                    "-setwebproxy" => {
                        entry.web_server = server;
                        entry.web_port = port;
                    }
                    "-setsecurewebproxy" => {
                        entry.secure_server = server;
                        entry.secure_port = port;
                    }
                    _ => {
                        entry.socks_server = server;
                        entry.socks_port = port;
                    }
                }
                Ok(CommandOutput::ok(""))
            }
            "-setwebproxystate" | "-setsecurewebproxystate" | "-setsocksfirewallproxystate" => {
                let entry = mac.get_mut(get_arg(1)).context("未知服务")?;
                let enabled = get_arg(2) == "on";
                match get_arg(0) {
                    "-setwebproxystate" => entry.web_enabled = enabled,
                    "-setsecurewebproxystate" => entry.secure_enabled = enabled,
                    _ => entry.socks_enabled = enabled,
                }
                Ok(CommandOutput::ok(""))
            }
            "-setautoproxystate" => {
                let entry = mac.get_mut(get_arg(1)).context("未知服务")?;
                entry.pac_enabled = get_arg(2) == "on";
                Ok(CommandOutput::ok(""))
            }
            "-setproxybypassdomains" => {
                let entry = mac.get_mut(get_arg(1)).context("未知服务")?;
                entry.bypass = args[2..]
                    .iter()
                    .filter(|domain| domain.as_str() != "Empty")
                    .cloned()
                    .collect();
                Ok(CommandOutput::ok(""))
            }
            other => bail!("未模拟的 networksetup 参数 {other}"),
        }
    }

    fn gsettings(&self, args: &[String]) -> Result<CommandOutput> {
        let get_arg = |index: usize| args.get(index).map(String::as_str).unwrap_or("");
        let schema = get_arg(1).to_owned();
        let key = get_arg(2).to_owned();
        let mut settings = self.gsettings.borrow_mut();
        match get_arg(0) {
            "get" => {
                if *self.unsaved_gnome.borrow()
                    && schema == "org.gnome.system.proxy"
                    && key == "mode"
                {
                    return Ok(CommandOutput {
                        success: true,
                        stdout: "'none'".into(),
                        stderr: String::new(),
                    });
                }
                Ok(CommandOutput::ok(
                    settings
                        .get(&(schema, key))
                        .cloned()
                        .unwrap_or_else(|| "''".into()),
                ))
            }
            "set" => {
                settings.insert((schema, key), get_arg(3).to_owned());
                Ok(CommandOutput::ok(""))
            }
            other => bail!("未模拟的 gsettings 参数 {other}"),
        }
    }

    fn kconfig(&self, program: &str, args: &[String]) -> Result<CommandOutput> {
        let key_index = args
            .iter()
            .position(|arg| arg == "--key")
            .context("缺少 --key")?
            + 1;
        let key = args[key_index].clone();
        let mut values = self.kde.borrow_mut();
        if program == "kreadconfig6" {
            let value = values
                .get(&key)
                .cloned()
                .flatten()
                .unwrap_or_else(|| "__proxyfilter_absent__".to_owned());
            return Ok(CommandOutput::ok(format!("{value}\n")));
        }
        let sep = args
            .iter()
            .position(|arg| arg == "--")
            .unwrap_or(args.len());
        if args[..sep].iter().any(|arg| arg == "--delete") {
            values.insert(key, None);
        } else if let Some(value) = args.last() {
            values.insert(key, Some(value.clone()));
        }
        Ok(CommandOutput::ok(""))
    }
}

fn target() -> SystemProxyTarget {
    SystemProxyTarget::Manual {
        server: "[::1]:17890".into(),
        bypass: "localhost;127.*;10.*".into(),
    }
}

#[test]
fn macos_does_not_treat_unreadable_settings_as_disabled() {
    struct Incomplete;
    impl CommandRunner for Incomplete {
        fn run(&self, _: &str, args: &[String]) -> Result<CommandOutput> {
            Ok(CommandOutput::ok(if args[0] == "-listallnetworkservices" {
                "Wi-Fi"
            } else {
                "Permission denied"
            }))
        }
        fn find(&self, _: &[&str]) -> Option<String> {
            None
        }
    }
    assert!(macos::capture(&Incomplete).is_err());
}

#[test]
fn macos_service_order_does_not_change_proxy_ownership() {
    let mut mock = MockRunner::with_services(&["Wi-Fi", "Thunderbolt"]);
    let first = macos::capture(&mock).unwrap();
    mock.services.reverse();
    assert_eq!(macos::capture(&mock).unwrap(), first);
}

#[test]
fn macos_captures_multiple_services_with_ipv6_and_bypass() {
    let mock = MockRunner::with_services(&["Wi-Fi", "Thunderbolt"]);
    {
        let mut mac = mock.mac.borrow_mut();
        let wifi = mac.get_mut("Wi-Fi").unwrap();
        wifi.web_enabled = true;
        wifi.secure_enabled = true;
        wifi.web_server = "::1".into();
        wifi.web_port = "17890".into();
        wifi.secure_server = "::1".into();
        wifi.secure_port = "17890".into();
        wifi.bypass = vec!["localhost".into(), "127.*".into()];
    }
    let services = macos::capture(&mock).unwrap();
    assert_eq!(
        services
            .iter()
            .map(|s| s.service.as_str())
            .collect::<Vec<_>>(),
        vec!["Thunderbolt", "Wi-Fi"]
    );
    let status = macos::read_status(&mock).unwrap();
    assert!(status.enabled);
    assert_eq!(status.server.as_deref(), Some("[::1]:17890"));
    assert_eq!(status.bypass.as_deref(), Some("localhost;127.*"));
}

#[test]
fn macos_applies_every_service_including_socks_and_bypass() {
    let mock = MockRunner::with_services(&["Wi-Fi", "Thunderbolt"]);
    let before = macos::capture(&mock).unwrap();
    macos::apply(&mock, &target(), &before).unwrap();
    for service in ["Wi-Fi", "Thunderbolt"] {
        assert!(mock.called("networksetup", &["-setwebproxy", service, "::1", "17890"]));
        assert!(mock.called(
            "networksetup",
            &["-setsocksfirewallproxy", service, "::1", "17890"]
        ));
        assert!(mock.called(
            "networksetup",
            &[
                "-setproxybypassdomains",
                service,
                "localhost",
                "127.*",
                "10.*"
            ]
        ));
    }
    let after = macos::capture(&mock).unwrap();
    assert!(macos::snapshot_matches_target(&target(), &after));
}

#[test]
fn macos_restore_reports_partial_failure_and_still_visits_later_keys() {
    let mock = MockRunner::with_services(&["Wi-Fi"]);
    {
        let mut mac = mock.mac.borrow_mut();
        let wifi = mac.get_mut("Wi-Fi").unwrap();
        wifi.web_enabled = true;
        wifi.web_server = "example.test".into();
        wifi.web_port = "3128".into();
        wifi.bypass = vec!["localhost".into()];
    }
    let snapshot = macos::capture(&mock).unwrap();
    mock.fail(
        "networksetup",
        &["-setwebproxy", "Wi-Fi", "example.test", "3128"],
    );
    assert!(macos::restore(&mock, &snapshot).is_err());
    assert!(mock.called(
        "networksetup",
        &["-setsocksfirewallproxystate", "Wi-Fi", "off"]
    ));
    mock.failures.borrow_mut().clear();
    macos::restore(&mock, &snapshot).unwrap();
    assert_eq!(macos::capture(&mock).unwrap(), snapshot);
}

#[test]
fn gnome_accepts_a_bypass_entry_with_characters_it_cannot_store() {
    let mock = MockRunner::gnome();
    let target = SystemProxyTarget::Manual {
        server: "127.0.0.1:17890".into(),
        bypass: "it's.example;localhost".into(),
    };
    let after = gnome::apply(&mock, &target).unwrap();
    assert!(gnome::snapshot_matches_target(&target, &after));
}

#[test]
fn gnome_applies_all_keys_and_reads_them_back() {
    let mock = MockRunner::gnome();
    gnome::apply(&mock, &target()).unwrap();
    assert!(mock.called(
        "gsettings",
        &["set", "org.gnome.system.proxy.http", "host", "'::1'"]
    ));
    assert!(mock.called(
        "gsettings",
        &[
            "set",
            "org.gnome.system.proxy",
            "ignore-hosts",
            "['localhost', '127.0.0.0/8', '10.0.0.0/8']"
        ]
    ));
    let snapshot = gnome::capture(&mock).unwrap();
    assert!(gnome::snapshot_matches_target(&target(), &snapshot));
    let status = gnome::read_status(&mock).unwrap();
    assert!(status.enabled);
    assert_eq!(status.server.as_deref(), Some("[::1]:17890"));
}

#[test]
fn gnome_rejects_missing_bus_warning_and_mismatched_readback() {
    let mut unsaved = MockRunner::gnome();
    unsaved.memory_backend = true;
    assert!(gnome::apply(&unsaved, &target()).is_err());
    assert_eq!(unsaved.calls.borrow().len(), 1);

    let mismatch = MockRunner::gnome();
    *mismatch.unsaved_gnome.borrow_mut() = true;
    assert!(gnome::apply(&mismatch, &target()).is_err());
}

#[test]
fn gnome_restore_continues_after_a_failed_key_and_verifies() {
    let mock = MockRunner::gnome();
    let snapshot = gnome::capture(&mock).unwrap();
    gnome::apply(&mock, &target()).unwrap();
    mock.fail(
        "gsettings",
        &["set", "org.gnome.system.proxy", "mode", "'none'"],
    );
    assert!(gnome::restore(&mock, &snapshot).is_err());
    assert!(mock.called(
        "gsettings",
        &["set", "org.gnome.system.proxy.http", "host", "''"]
    ));
    mock.failures.borrow_mut().clear();
    gnome::restore(&mock, &snapshot).unwrap();
    assert_eq!(gnome::capture(&mock).unwrap(), snapshot);
}

#[test]
fn kde_applies_every_key_and_reads_back_ipv6() {
    let mock = MockRunner::kde();
    kde::apply(&mock, &target()).unwrap();
    assert!(mock.called(
        "kwriteconfig6",
        &[
            "--file",
            "kioslaverc",
            "--group",
            "Proxy Settings",
            "--key",
            "httpProxy",
            "--",
            "http://[::1] 17890"
        ]
    ));
    let snapshot = kde::capture(&mock).unwrap();
    assert!(kde::snapshot_matches_target(&target(), &snapshot));
    let status = kde::read_status(&mock).unwrap();
    assert!(status.enabled);
    assert_eq!(status.server.as_deref(), Some("[::1]:17890"));
}

#[test]
fn kde_restore_deletes_absent_keys_and_propagates_failure() {
    let mock = MockRunner::kde();
    mock.kde.borrow_mut().remove("Proxy Config Script");
    let snapshot = kde::capture(&mock).unwrap();
    kde::apply(&mock, &target()).unwrap();
    mock.fail(
        "kwriteconfig6",
        &[
            "--file",
            "kioslaverc",
            "--group",
            "Proxy Settings",
            "--key",
            "ProxyType",
            "--",
            "0",
        ],
    );
    assert!(kde::restore(&mock, &snapshot).is_err());
    assert!(mock.called(
        "kwriteconfig6",
        &[
            "--file",
            "kioslaverc",
            "--group",
            "Proxy Settings",
            "--key",
            "Proxy Config Script",
            "--delete"
        ]
    ));
    mock.failures.borrow_mut().clear();
    kde::restore(&mock, &snapshot).unwrap();
    assert_eq!(kde::capture(&mock).unwrap(), snapshot);
}

#[test]
fn linux_dispatch_rejects_desktop_switch_between_capture_and_write() {
    let mock = MockRunner::kde();
    assert!(linux::apply(&mock, &target(), None, None, Some("KDE"), None).is_err());
    assert!(linux::apply(
        &mock,
        &target(),
        None,
        Some(&kde::capture(&mock).unwrap()),
        Some("GNOME"),
        None
    )
    .is_err());
}

#[test]
fn helper_parsers_cover_ipv6_and_bypass_forms() {
    assert_eq!(
        kde::parse_proxy_url("socks://[::1] 7890").as_deref(),
        Some("[::1]:7890")
    );
    assert_eq!(
        kde::parse_proxy_url("http://10.0.0.1:3128/").as_deref(),
        Some("10.0.0.1:3128")
    );
    assert_eq!(parse_gvariant_list("['a', 'b']"), vec!["a", "b"]);
    assert_eq!(parse_gvariant_list("[]"), Vec::<String>::new());
    assert_eq!(parse_gvariant_list("@as []"), Vec::<String>::new());
    assert_eq!(
        parse_gvariant_string("\"it's local\"").as_deref(),
        Some("it's local")
    );
    assert_eq!(format_server("::1", 80), "[::1]:80");
    assert_eq!(
        macos_bypass_domains("localhost;172.2?.*;<local>;10.*"),
        vec![
            "localhost",
            "172.20.*",
            "172.21.*",
            "172.22.*",
            "172.23.*",
            "172.24.*",
            "172.25.*",
            "172.26.*",
            "172.27.*",
            "172.28.*",
            "172.29.*",
            "10.*"
        ]
    );
}
