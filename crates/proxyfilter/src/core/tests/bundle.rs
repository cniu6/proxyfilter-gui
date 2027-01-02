use super::*;
use proxyfilter_core::{decode_bundle, AppConfig, ProxyNode, ProxyProtocol};

fn booted(cfg: AppConfig) -> (TempDir, Arc<UnifiedCore>) {
    let dir = tempfile::tempdir().unwrap();
    PersistenceStore::new(dir.path()).save_config(&cfg).unwrap();
    let core = UnifiedCore::boot_desktop(dir.path().to_owned()).unwrap();
    (dir, core)
}

fn with_node(id: &str) -> AppConfig {
    AppConfig {
        active_engine: EngineMode::MixedInbound,
        auto_start_listener: false,
        mixed_listen_addr: free_addr().to_string(),
        proxies: vec![ProxyNode {
            ipsec_psk: None,
            id: id.to_owned(),
            name: id.to_owned(),
            protocol: ProxyProtocol::Socks5,
            host: "127.0.0.1".to_owned(),
            port: 1080,
            username: None,
            password: None,
            cipher: None,
            tls_skip_verify: false,
            tls_fragment: false,
            supports_udp: true,
            bind_nic_id: None,
            dns: Vec::new(),
            tags: vec![],
            latency_ms: None,
            healthy: false,
        }],
        ..Default::default()
    }
}

#[test]
fn a_whole_setup_moves_to_another_data_directory() {
    let (_old_dir, old) = booted(with_node("old-node"));
    old.save_profile_as("Office").unwrap();
    let text = old.export_bundle("theme = \"dark\"\n".to_owned()).unwrap();

    let (_new_dir, new) = booted(with_node("new-node"));
    let bundle = decode_bundle(&text).unwrap();
    new.import_bundle(bundle.clone()).unwrap();

    assert_eq!(new.config.read().proxies[0].id, "old-node");
    let names: Vec<String> = new
        .list_profiles()
        .unwrap()
        .into_iter()
        .map(|info| info.name)
        .collect();
    // The imported profile, and a backup of what it replaced.
    assert!(names.iter().any(|name| name == "Office"), "{names:?}");
    assert_eq!(names.len(), 2, "{names:?}");
    let active = new.config.read().active_profile.clone();
    assert!(active.is_some());

    // Importing the same file again adds no duplicate.
    new.import_bundle(bundle).unwrap();
    assert_eq!(new.list_profiles().unwrap().len(), 2);
    assert_eq!(new.config.read().active_profile, active);
}

#[test]
fn import_bundle_disambiguates_case_colliding_profile_names() {
    let (_old_dir, old) = booted(with_node("from-bundle"));
    old.save_profile_as("Office").unwrap();
    let text = old.export_bundle(String::new()).unwrap();

    let (_new_dir, new) = booted(with_node("local-office"));
    new.save_profile_as("office").unwrap();

    let bundle = decode_bundle(&text).unwrap();
    new.import_bundle(bundle).unwrap();
    let names: Vec<String> = new
        .list_profiles()
        .unwrap()
        .into_iter()
        .map(|info| info.name)
        .collect();
    assert!(names.iter().any(|n| n == "office"), "{names:?}");
    assert!(names.iter().any(|n| n == "Office (2)"), "{names:?}");
}
