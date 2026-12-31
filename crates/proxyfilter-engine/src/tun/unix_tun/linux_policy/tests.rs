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
fn the_kill_watcher_gets_the_same_undo_list_as_a_normal_stop() {
    let mut policy = Policy::default();
    policy.install("-4", "tun0", |_| Ok(())).unwrap();
    policy.install("-6", "tun0", |_| Ok(())).unwrap();
    let watched = policy.undo_commands();
    let mut stopped = Vec::new();
    policy.rollback(|args| {
        stopped.push(args.to_vec());
        Ok(())
    });
    assert_eq!(watched, stopped);
    assert_eq!(watched.len(), 6);
    assert!(watched.iter().all(|args| args[2] == "del"));
    // The capture rule goes first, so traffic stops entering our table first.
    assert_eq!(watched[0][..5], ["-6", "rule", "del", "pref", "1899"]);
    assert!(policy.undo_commands().is_empty());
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

#[test]
fn rules_of_a_killed_instance_are_reclaimed_only_when_our_table_is_empty() {
    let rules = "0:\tfrom all lookup local\n1898:\tfrom all lookup main suppress_prefixlength 0\n1899:\tnot from all fwmark 0x1898 lookup 1898\n32766:\tfrom all lookup main\n";
    let stale = stale_rules(rules, "local 127.0.0.1 dev lo table local\n");
    assert_eq!(
        stale.iter().map(|a| a.join(" ")).collect::<Vec<_>>(),
        [
            "rule del pref 1898 lookup main suppress_prefixlength 0",
            "rule del pref 1899 not fwmark 0x1898 lookup 1898",
        ]
    );
    // What `ip -N` prints on a real host: the main table as its number.
    let numeric = "0:\tfrom all lookup 255\n1898:\tfrom all lookup 254 suppress_prefixlength 0\n1899:\tnot from all fwmark 0x1898 lookup 1898\n";
    assert_eq!(stale_rules(numeric, "").len(), 2);
    // A running instance still has its default route in table 1898.
    assert!(stale_rules(rules, "default dev pf-tun0 table 1898 scope link\n").is_empty());
    // Someone else's rule at our preference is not ours.
    assert!(stale_rules("1899:\tfrom 10.0.0.0/8 lookup 1898\n", "").is_empty());
}

#[test]
fn conflicting_default_slot_falls_back_to_next_free_slot_across_families() {
    // Default slot 1898/1899 free -> chosen first.
    let clean = [("0: from all lookup local", "")];
    assert_eq!(select_slot(&clean), Some(PolicySlot::default()));

    // Slot 1898 occupied on v4, slot 1900 occupied on v6 -> picks 1902/1903.
    let v4_rules = "1898: from all lookup main\n";
    let v6_rules = "";
    let v6_routes = "default dev wg0 table 1900\n";
    let picked = select_slot(&[(v4_rules, ""), (v6_rules, v6_routes)])
        .expect("must fall back to next free slot");
    assert_eq!(
        picked,
        PolicySlot {
            table: 1902,
            keep_specific: 1902,
            capture: 1903,
        }
    );

    let mut policy = Policy::with_slot(picked);
    let mut cmds = Vec::new();
    policy
        .install("-4", "pf-tun0", |args| {
            cmds.push(args.join(" "));
            Ok(())
        })
        .unwrap();
    assert_eq!(
        cmds,
        [
            "-4 route add default dev pf-tun0 table 1902",
            "-4 rule add pref 1902 lookup main suppress_prefixlength 0",
            "-4 rule add pref 1903 not fwmark 0x1898 lookup 1902",
        ]
    );
    assert_eq!(
        policy.undo_commands()[0][..5],
        ["-4", "rule", "del", "pref", "1903"]
    );

    // Fallback slot stale rules are also reclaimed safely when its table is empty.
    let stale_fallback = stale_rules_for_slot(
        "1902:\tfrom all lookup main suppress_prefixlength 0\n1903:\tnot from all fwmark 0x1898 lookup 1902\n",
        "",
        picked,
    );
    assert_eq!(stale_fallback.len(), 2);
}
