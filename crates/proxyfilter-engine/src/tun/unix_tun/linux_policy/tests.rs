use super::*;

#[test]
fn both_families_keep_specific_main_routes_and_bypass_marked_traffic() {
    for family in ["-4", "-6"] {
        let commands = plan(family, "pf-tun0").map(|args| args.join(" "));
        assert_eq!(
            commands,
            [
                format!("{family} route add default dev pf-tun0 table 1898"),
                format!("{family} rule add pref 1898 lookup main suppress_prefixlength 0"),
                format!("{family} rule add pref 1899 not fwmark 0x1898 lookup 1898"),
            ]
        );
    }
}

#[test]
fn each_failure_removes_only_installed_entries_in_reverse_order() {
    for success_count in 0..=6 {
        let mut policy = Policy::default();
        let mut installed = Vec::new();
        let result = ["-4", "-6"].into_iter().try_for_each(|family| {
            policy.install(family, "pf-tun0", |args| {
                anyhow::ensure!(installed.len() < success_count, "simulated failure");
                installed.push(args.join(" "));
                Ok(())
            })
        });
        assert_eq!(result.is_ok(), success_count == 6);
        let mut removed = Vec::new();
        policy.rollback(|args| {
            removed.push(args.join(" "));
            Ok(())
        });
        assert_eq!(removed.len(), success_count);
        assert_eq!(
            removed,
            installed
                .iter()
                .rev()
                .map(|s| s.replace(" add ", " del "))
                .collect::<Vec<_>>()
        );
        policy.rollback(|_| panic!("already removed"));
    }
}

#[test]
fn a_failed_removal_does_not_skip_other_entries() {
    let mut policy = Policy::default();
    policy.install("-4", "tun0", |_| Ok(())).unwrap();
    let mut attempts = 0;
    policy.rollback(|args| {
        assert_eq!(args[0], "-4");
        attempts += 1;
        anyhow::bail!("simulated failure")
    });
    assert_eq!(attempts, 3);
}

#[test]
fn existing_rules_and_tables_are_never_replaced() {
    assert!(!available("1899: from all lookup another", ""));
    assert!(!available("1898: from all lookup main", ""));
    assert!(!available("", "default dev tun-old table 1898"));
    assert!(available(
        "0: from all lookup local\n32766: from all lookup main",
        ""
    ));
}
