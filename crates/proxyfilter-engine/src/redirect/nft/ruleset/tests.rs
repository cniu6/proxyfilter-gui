use super::*;
use std::collections::BTreeMap;

const V4: Ports = Ports {
    tcp4: 4001,
    tcp6: None,
    udp4: 4003,
    udp6: None,
};
const V6: Ports = Ports {
    tcp4: 4001,
    tcp6: Some(4002),
    udp4: 4003,
    udp6: Some(4004),
};

/// In-memory command sink. No test below touches `nft`, `ip`, the host
/// routing table, or any privileged operation.
#[derive(Default)]
struct Fake {
    mutations: Vec<String>,
    tables: String,
    rules: BTreeMap<String, String>,
    routes: BTreeMap<String, String>,
    fail_at: Option<usize>,
    fail_delete: bool,
    delete_attempts: usize,
    attempted: Vec<String>,
}

impl Fake {
    fn blank() -> Self {
        let empty: BTreeMap<String, String> =
            [("-4".into(), String::new()), ("-6".into(), String::new())]
                .into_iter()
                .collect();
        Self {
            rules: empty.clone(),
            routes: empty,
            ..Default::default()
        }
    }

    fn handle(&mut self, bin: &str, args: &[&str], _input: &str) -> Result<String> {
        let read =
            (bin == "nft" && args == ["list", "tables"]) || (bin == "ip" && args.contains(&"show"));
        let cmd = format!("{bin} {}", args.join(" "));
        self.attempted.push(cmd.clone());
        if !read {
            let is_delete = args.iter().any(|a| *a == "del" || *a == "delete");
            if is_delete {
                self.delete_attempts += 1;
                if self.fail_delete {
                    anyhow::bail!("simulated delete failure");
                }
                return Ok(String::new());
            }
            if self.fail_at == Some(self.mutations.len()) {
                anyhow::bail!("simulated failure");
            }
            self.mutations.push(cmd);
        }
        match (bin, args) {
            ("nft", ["list", "tables"]) => Ok(self.tables.clone()),
            ("ip", ["-N", family, "rule", "show"]) => {
                Ok(self.rules.get(*family).cloned().unwrap_or_default())
            }
            ("ip", ["-N", family, "route", "show", "table", "all"]) => {
                Ok(self.routes.get(*family).cloned().unwrap_or_default())
            }
            _ => Ok(String::new()),
        }
    }

    fn install(&mut self, ports: Ports) -> Result<Installed> {
        install_with(|b, a, i| self.handle(b, a, i), ports)
    }
}

fn expected_adds(ports: Ports) -> Vec<String> {
    let mut cmds = vec!["nft -f -".to_owned()];
    let table = ROUTE_TABLE.to_string();
    for family in families(ports) {
        cmds.push(format!(
            "ip {family} route add local default dev lo table {table}"
        ));
        cmds.push(format!(
            "ip {family} rule add pref {RULE_PREF} fwmark {UDP_MARK:#x} lookup {table}"
        ));
    }
    cmds
}

fn expected_undo(adds: &[String]) -> Vec<String> {
    if !adds.iter().any(|s| s == "nft -f -") {
        return Vec::new();
    }
    let mut undo: Vec<String> = adds
        .iter()
        .rev()
        .filter(|s| s.as_str() != "nft -f -")
        .map(|s| s.replacen(" add ", " del ", 1))
        .collect();
    undo.push(format!("nft delete table inet {TABLE}"));
    undo
}

#[test]
fn script_redirects_tcp_and_diverts_marked_udp_per_family() {
    let text = script(Ports {
        tcp4: 4001,
        tcp6: Some(4002),
        udp4: 4003,
        udp6: Some(4004),
    });
    assert!(text.starts_with(&format!("create table inet {TABLE}\n")));
    assert!(text.contains("meta nfproto ipv4 meta l4proto tcp redirect to :4001"));
    assert!(text.contains("meta nfproto ipv6 meta l4proto tcp redirect to :4002"));
    assert!(text.contains("tproxy ip to 127.0.0.1:4003 accept"));
    assert!(text.contains("tproxy ip6 to [::1]:4004 accept"));
    // Our own marked sockets leave both output chains before any redirect.
    for chain in ["nat_out", "mark_out"] {
        let body = text.split(&format!("chain {chain}")).nth(1).unwrap();
        let bypass = body.find("meta mark 0x1898 return").unwrap();
        let action = body
            .find("redirect")
            .or_else(|| body.find("mark set"))
            .unwrap();
        assert!(bypass < action);
    }
}

#[test]
fn script_without_ipv6_ports_has_no_ipv6_redirect() {
    let text = script(Ports {
        tcp4: 1,
        tcp6: None,
        udp4: 2,
        udp6: None,
    });
    assert!(!text.contains("nfproto ipv6"));
    assert!(text.contains("meta nfproto ipv4 meta l4proto udp meta mark set"));
    assert!(!text.contains("\n    meta l4proto udp meta mark set"));
    assert_eq!(
        families(Ports {
            tcp4: 1,
            tcp6: None,
            udp4: 2,
            udp6: None
        }),
        ["-4"]
    );
}

#[test]
#[cfg(target_os = "linux")]
fn occupied_table_or_rule_is_rejected_before_any_mutation() {
    for (tables, rules, routes) in [
        (
            format!("table inet {TABLE}\n"),
            String::new(),
            String::new(),
        ),
        (
            String::new(),
            format!("{RULE_PREF}: from all fwmark 0x1897 lookup {ROUTE_TABLE}\n"),
            String::new(),
        ),
        (
            String::new(),
            format!("1234: from all lookup {ROUTE_TABLE}\n"),
            String::new(),
        ),
        (
            String::new(),
            String::new(),
            format!("local 10.0.0.1 dev lo table {ROUTE_TABLE}\n"),
        ),
    ] {
        let mut fake = Fake::blank();
        fake.tables = tables;
        fake.rules.insert("-4".into(), rules);
        fake.routes.insert("-4".into(), routes);
        let result = fake.install(V4);
        assert!(result.is_err(), "expected preflight to reject occupancy");
        assert!(
            fake.mutations.is_empty(),
            "install must not mutate on preflight failure: {:?}",
            fake.mutations
        );
    }
}

#[test]
fn unrelated_table_and_default_rules_are_allowed() {
    let mut fake = Fake::blank();
    fake.tables = "table inet docker\n".into();
    fake.rules.insert(
        "-4".into(),
        "0: from all lookup local\n32766: from all lookup main\n".into(),
    );
    fake.install(V4).unwrap();
    assert_eq!(fake.mutations, expected_adds(V4));
}

#[test]
fn every_partial_failure_undoes_only_installed_entries_in_reverse_order() {
    let total = expected_adds(V6).len();
    for success_count in 0..total {
        for rollback_ok in [true, false] {
            let mut fake = Fake::blank();
            fake.fail_at = Some(success_count);
            fake.fail_delete = !rollback_ok;
            let result = fake.install(V6);
            assert!(result.is_err(), "simulated failure must propagate");
            assert_eq!(fake.mutations.len(), success_count);
            assert_eq!(fake.mutations, expected_adds(V6)[..success_count]);
            let deletes: Vec<_> = fake
                .attempted
                .iter()
                .filter(|c| c.contains(" del ") || c.contains(" delete "))
                .cloned()
                .collect();
            assert_eq!(
                deletes,
                expected_undo(&fake.mutations),
                "rollback must undo only our successful additions"
            );
            assert_eq!(
                fake.delete_attempts > 0,
                !expected_undo(&fake.mutations).is_empty(),
                "success_count={success_count} rollback_ok={rollback_ok}"
            );
        }
    }
    let mut ok = Fake::blank();
    ok.install(V6).unwrap();
    assert_eq!(ok.mutations, expected_adds(V6));
    assert_eq!(ok.delete_attempts, 0);
}

#[test]
fn ipv4_only_install_touches_neither_ipv6_rule_nor_route() {
    let mut fake = Fake::blank();
    // The host may have IPv6 routes in our numeric table; IPv4-only startup
    // must neither inspect nor touch them.
    fake.routes
        .insert("-6".into(), "local default dev lo table 1897\n".into());
    fake.install(V4).unwrap();
    assert!(fake.mutations.iter().all(|c| !c.starts_with("ip -6 ")));
    let mut failing = Fake::blank();
    // Fail an actual add, not the trailing rollback delete.
    failing.fail_at = Some(expected_adds(V4).len() - 1);
    assert!(failing.install(V4).is_err());
    assert!(failing.attempted.iter().all(|c| !c.starts_with("ip -6 ")));

    let mut running = Fake::blank();
    let mut installed = running.install(V4).unwrap();
    let before = running.attempted.len();
    installed.stop(|b, a| running.handle(b, a, "")).unwrap();
    assert!(
        running.attempted[before..]
            .iter()
            .all(|c| !c.starts_with("ip -6 ")),
        "IPv4-only stop and rollback must not touch IPv6"
    );
}

#[test]
fn failed_stop_reports_the_error_and_attempts_the_remaining_cleanup() {
    let mut fake = Fake::blank();
    let mut installed = fake.install(V6).unwrap();
    fake.fail_delete = true;
    assert!(installed.stop(|b, a| fake.handle(b, a, "")).is_err());
    assert_eq!(fake.delete_attempts, expected_adds(V6).len());
}

#[test]
fn stop_removes_exactly_what_the_running_handle_added() {
    let mut fake = Fake::blank();
    let mut installed = fake.install(V6).unwrap();
    let before = fake.attempted.len();
    installed.stop(|b, a| fake.handle(b, a, "")).unwrap();
    assert_eq!(
        fake.attempted[before..],
        expected_undo(&expected_adds(V6)),
        "normal stop must not flush table 1897 or delete by preference"
    );
    assert!(
        fake.attempted[before..]
            .iter()
            .all(|c| !c.contains(" flush ")),
        "no route flush on normal stop"
    );
}
