use super::*;
use crate::problem::Problem;
use proxyfilter_core::{
    decode_bundle, decode_profile_toml, is_encrypted_bytes, ProxyNode, ProxyProtocol, RoutingRule,
    TransportProtocol,
};

fn secret_node(id: &str, host: &str, user: &str, pw: &str) -> ProxyNode {
    ProxyNode {
        ipsec_psk: None,
        id: id.to_owned(),
        name: format!("node-{id}"),
        protocol: ProxyProtocol::Socks5,
        host: host.to_owned(),
        port: 1080,
        username: Some(user.to_owned()),
        password: Some(pw.to_owned()),
        cipher: None,
        tls_skip_verify: false,
        tls_fragment: false,
        supports_udp: true,
        bind_nic_id: None,
        dns: Vec::new(),
        tags: vec!["enc".to_owned()],
        latency_ms: None,
        healthy: false,
    }
}

fn secret_rule(id: &str, domain: &str, node_id: &str) -> RoutingRule {
    RoutingRule {
        id: id.to_owned(),
        name: format!("rule-{id}"),
        enabled: true,
        priority: 100,
        processes: vec![],
        domains: vec![domain.to_owned()],
        cidrs: vec![],
        ports: vec![],
        protocol: TransportProtocol::Any,
        action: RuleAction::Proxy(node_id.to_owned()),
        via_nic: None,
        nic_missing_policy: Default::default(),
        udp_action: None,
        udp_egress: None,
        match_any_host: false,
        group: None,
        tags: vec![],
        hit_count: 0,
    }
}

fn assert_all_managed_files_encrypted_without_leaks(data_dir: &Path, secrets: &[&str]) {
    let mut checked = 0usize;
    for path in [
        data_dir.join("config.toml"),
        data_dir.join("config.toml.bak"),
    ] {
        if path.exists() {
            let bytes = fs::read(&path).unwrap();
            assert!(
                is_encrypted_bytes(&bytes),
                "{} must be encrypted",
                path.display()
            );
            for secret in secrets {
                assert!(
                    !bytes.windows(secret.len()).any(|w| w == secret.as_bytes()),
                    "{} leaked plaintext marker",
                    path.display()
                );
            }
            checked += 1;
        }
    }
    let profiles_dir = data_dir.join("profiles");
    if profiles_dir.exists() {
        for entry in fs::read_dir(&profiles_dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            if !name.ends_with(".toml") && !name.ends_with(".toml.bak") {
                continue;
            }
            let bytes = fs::read(&path).unwrap();
            assert!(
                is_encrypted_bytes(&bytes),
                "{} must be encrypted",
                path.display()
            );
            for secret in secrets {
                assert!(
                    !bytes.windows(secret.len()).any(|w| w == secret.as_bytes()),
                    "{} leaked plaintext marker",
                    path.display()
                );
            }
            checked += 1;
        }
    }
    assert!(checked > 0, "expected at least one managed file to verify");
}

#[test]
fn unified_core_encrypt_unlock_rotate_and_disable_lifecycle() {
    let (dir, core, _addr) = fixture();
    let profile_id = core.save_profile_as("EncryptedProfile").unwrap();
    let cfg_path = dir.path().join("config.toml");
    let prof_path = dir
        .path()
        .join("profiles")
        .join(format!("{profile_id}.toml"));

    assert!(!core.is_encrypted());
    assert!(!is_encrypted_bytes(&fs::read(&cfg_path).unwrap()));
    assert!(!is_encrypted_bytes(&fs::read(&prof_path).unwrap()));

    core.enable_encryption("core-pass-1").unwrap();
    assert!(core.is_encrypted());
    assert!(is_encrypted_bytes(&fs::read(&cfg_path).unwrap()));
    assert!(is_encrypted_bytes(&fs::read(&prof_path).unwrap()));
    let enc_snapshot = fs::read(&cfg_path).unwrap();

    // Shutdown clears and zeroizes the in-memory session key.
    core.shutdown().unwrap();
    assert!(!core.is_encrypted());
    drop(core);

    // Boot without passphrase fails cleanly with PF1040 and leaves files untouched.
    let err_locked = UnifiedCore::boot_process_with_passphrase(dir.path().to_owned(), None)
        .err()
        .expect("encrypted boot without passphrase must fail");
    assert_eq!(Problem::from_error(&err_locked).code(), "PF1040");
    assert_eq!(fs::read(&cfg_path).unwrap(), enc_snapshot);

    // Boot with wrong passphrase fails cleanly with PF1041 and leaves files untouched.
    let err_wrong =
        UnifiedCore::boot_process_with_passphrase(dir.path().to_owned(), Some("wrong-pass"))
            .err()
            .expect("encrypted boot with wrong passphrase must fail");
    assert_eq!(Problem::from_error(&err_wrong).code(), "PF1041");
    assert_eq!(fs::read(&cfg_path).unwrap(), enc_snapshot);

    // Boot with correct passphrase unlocks config and encrypted profile library.
    let core =
        UnifiedCore::boot_process_with_passphrase(dir.path().to_owned(), Some("core-pass-1"))
            .unwrap();
    assert!(core.is_encrypted());
    let listed = core.list_profiles().unwrap();
    assert!(listed
        .iter()
        .any(|p| p.id == profile_id && p.error.is_none()));

    // Rotate passphrase while running.
    assert_eq!(
        Problem::from_error(&core.change_passphrase("wrong", "core-pass-2").unwrap_err()).code(),
        "PF1041"
    );
    core.change_passphrase("core-pass-1", "core-pass-2")
        .unwrap();
    core.shutdown().unwrap();
    drop(core);

    let err_old =
        UnifiedCore::boot_process_with_passphrase(dir.path().to_owned(), Some("core-pass-1"))
            .err()
            .expect("old passphrase must stop working");
    assert_eq!(Problem::from_error(&err_old).code(), "PF1041");

    let core =
        UnifiedCore::boot_process_with_passphrase(dir.path().to_owned(), Some("core-pass-2"))
            .unwrap();
    // Disable requires confirmation with current passphrase.
    assert_eq!(
        Problem::from_error(&core.disable_encryption("core-pass-1").unwrap_err()).code(),
        "PF1041"
    );
    assert!(core.is_encrypted());
    core.disable_encryption("core-pass-2").unwrap();
    assert!(!core.is_encrypted());
    assert!(!is_encrypted_bytes(&fs::read(&cfg_path).unwrap()));
    assert!(!is_encrypted_bytes(&fs::read(&prof_path).unwrap()));
    core.shutdown().unwrap();
}

#[test]
fn end_to_end_encrypted_operations_bundle_reload_rotate_and_disable() {
    let node_host = "198.51.100.77";
    let node_user = "vault-user-alpha";
    let node_pw = ["s3cr3t", "tok", "9911"].join("-");
    let rule_domain = ".private-vault.example";
    let imported_pw = ["imp", "tok", "8822"].join("-");
    let imported_host = "203.0.113.55";
    let secrets = [
        node_host,
        node_user,
        node_pw.as_str(),
        rule_domain,
        imported_pw.as_str(),
        imported_host,
    ];

    let (dir, core, _addr) = fixture();
    let mut cfg = core.config.read().clone();
    cfg.proxies
        .push(secret_node("n1", node_host, node_user, &node_pw));
    cfg.rules.push(secret_rule("r1", rule_domain, "n1"));
    cfg.default_action = RuleAction::Proxy("n1".to_owned());
    core.apply_config(cfg).unwrap();
    let first_id = core.save_profile_as("VaultMain").unwrap();

    // Enable encryption and ensure zero plaintext secret leak across all managed files.
    core.enable_encryption("enc-pass-v1").unwrap();
    assert!(core.is_encrypted());
    assert_all_managed_files_encrypted_without_leaks(dir.path(), &secrets);

    // Config edit while encrypted.
    let mut edited_cfg = core.config.read().clone();
    edited_cfg.default_action = RuleAction::Direct;
    core.apply_config(edited_cfg).unwrap();
    assert_all_managed_files_encrypted_without_leaks(dir.path(), &secrets);

    // Profile create, rename, TOML edit, switch, and delete while encrypted.
    let mut second_profile = core.config.read().routing_profile("VaultTemp");
    second_profile.rules[0].domains = vec![".temp-vault.example".to_owned()];
    let second_id = core.import_profile("VaultTemp", second_profile).unwrap();
    core.rename_profile(&second_id, "VaultRenamed").unwrap();

    let raw_toml = core.read_profile_toml(Some(&second_id)).unwrap();
    assert!(raw_toml.contains(".temp-vault.example"));
    let updated_toml = raw_toml.replace(".temp-vault.example", ".edited-vault.example");
    core.save_profile_toml(&second_id, &updated_toml).unwrap();

    core.switch_profile(&second_id).unwrap();
    assert_eq!(core.active_profile().as_deref(), Some(second_id.as_str()));
    assert_eq!(
        core.config.read().rules[0].domains,
        [".edited-vault.example"]
    );
    assert_all_managed_files_encrypted_without_leaks(
        dir.path(),
        &[
            node_host,
            node_user,
            node_pw.as_str(),
            rule_domain,
            ".edited-vault.example",
        ],
    );

    // Switch back to first profile and delete the temporary profile.
    core.switch_profile(&first_id).unwrap();
    core.delete_profile(&second_id).unwrap();
    assert!(core
        .list_profiles()
        .unwrap()
        .iter()
        .all(|p| p.id != second_id));
    assert_all_managed_files_encrypted_without_leaks(dir.path(), &secrets);

    // Export bundle produces plaintext containing the expected secrets/config.
    let bundle_text = core.export_bundle("theme = \"dark\"\n".to_owned()).unwrap();
    assert!(bundle_text.contains(node_pw.as_str()));
    assert!(bundle_text.contains(node_host));
    assert!(bundle_text.contains("VaultMain"));

    // Import a bundle carrying new secrets into the encrypted core; disk must stay encrypted.
    let mut external_bundle = decode_bundle(&bundle_text).unwrap();
    external_bundle.config.proxies = vec![secret_node(
        "n-imp",
        imported_host,
        "imp-user",
        &imported_pw,
    )];
    external_bundle.config.rules = vec![secret_rule("r-imp", ".imported.example", "n-imp")];
    external_bundle.config.default_action = RuleAction::Proxy("n-imp".to_owned());
    let mut imp_prof = external_bundle.config.routing_profile("ImportedVault");
    imp_prof.name = "ImportedVault".to_owned();
    external_bundle.profiles = vec![proxyfilter_core::BundleProfile {
        profile: imp_prof,
        active: true,
    }];
    core.import_bundle(external_bundle).unwrap();
    assert_eq!(core.config.read().proxies[0].host, imported_host);
    assert_all_managed_files_encrypted_without_leaks(dir.path(), &secrets);

    // Rotate passphrase; old passphrase fails with PF1041, missing fails with PF1040.
    core.change_passphrase("enc-pass-v1", "enc-pass-v2")
        .unwrap();
    core.shutdown().unwrap();
    drop(core);

    let missing_err = UnifiedCore::boot_process_with_passphrase(dir.path().to_owned(), None)
        .err()
        .expect("missing passphrase must fail");
    assert_eq!(Problem::from_error(&missing_err).code(), "PF1040");

    let wrong_err =
        UnifiedCore::boot_process_with_passphrase(dir.path().to_owned(), Some("enc-pass-v1"))
            .err()
            .expect("old passphrase must fail");
    assert_eq!(Problem::from_error(&wrong_err).code(), "PF1041");

    // Reboot with new passphrase and exercise reload_config while encrypted.
    let core =
        UnifiedCore::boot_process_with_passphrase(dir.path().to_owned(), Some("enc-pass-v2"))
            .unwrap();
    assert!(core.is_encrypted());
    core.reload_config().unwrap();
    assert_eq!(core.config.read().proxies[0].host, imported_host);
    assert_all_managed_files_encrypted_without_leaks(dir.path(), &secrets);

    // Tampered config.toml with an intact encrypted backup rejects reload with PF1003
    // (backup fallback warning refused) without mutating live config; tampering the
    // backup as well surfaces PF1041 directly.
    let cfg_path = dir.path().join("config.toml");
    let bak_path = dir.path().join("config.toml.bak");
    let good_enc = fs::read(&cfg_path).unwrap();
    let good_bak = bak_path.exists().then(|| fs::read(&bak_path).unwrap());
    let mut tampered = good_enc.clone();
    let last = tampered.len() - 1;
    tampered[last] ^= 0x55;
    fs::write(&cfg_path, &tampered).unwrap();
    if let Some(ref bak) = good_bak {
        let reload_err = core.reload_config().unwrap_err();
        assert_eq!(Problem::from_error(&reload_err).code(), "PF1003");
        assert_eq!(core.config.read().proxies[0].host, imported_host);

        let mut tampered_bak = bak.clone();
        let bak_last = tampered_bak.len() - 1;
        tampered_bak[bak_last] ^= 0x55;
        fs::write(&bak_path, &tampered_bak).unwrap();
    }
    let reload_err = core.reload_config().unwrap_err();
    assert_eq!(Problem::from_error(&reload_err).code(), "PF1041");
    assert_eq!(core.config.read().proxies[0].host, imported_host);
    fs::write(&cfg_path, &good_enc).unwrap();
    if let Some(ref bak) = good_bak {
        fs::write(&bak_path, bak).unwrap();
    }

    // Disable encryption and verify every config.toml & profiles/*.toml is valid plaintext TOML.
    core.disable_encryption("enc-pass-v2").unwrap();
    assert!(!core.is_encrypted());
    let plain_cfg_text = fs::read_to_string(&cfg_path).unwrap();
    assert!(!is_encrypted_bytes(plain_cfg_text.as_bytes()));
    let parsed_cfg: AppConfig = toml::from_str(&plain_cfg_text).unwrap();
    assert_eq!(parsed_cfg.proxies[0].host, imported_host);
    assert_eq!(
        parsed_cfg.proxies[0].password.as_deref(),
        Some(imported_pw.as_str())
    );

    let mut plain_profiles = 0usize;
    for entry in fs::read_dir(dir.path().join("profiles")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "toml") {
            let text = fs::read_to_string(&path).unwrap();
            assert!(!is_encrypted_bytes(text.as_bytes()));
            decode_profile_toml(&text).unwrap();
            plain_profiles += 1;
        }
    }
    assert!(plain_profiles >= 2, "expected VaultMain and ImportedVault");
    core.shutdown().unwrap();
}
