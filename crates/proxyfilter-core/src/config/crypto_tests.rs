use super::crypto::{
    decrypt_bytes, encrypt_bytes, inspect_params, is_encrypted_bytes, unlock_from_bytes,
    Argon2Params, CryptoError, DocKind, SessionKey, ENVELOPE_MAGIC,
};
use super::encryption::{
    fail_next_marker_remove, fail_next_migration_at, fail_next_migration_sync_at,
};
use super::{AppConfig, PersistenceStore};
use crate::model::{ProxyNode, ProxyProtocol, RuleAction};
use crate::profiles::ProfileLibrary;
use std::fs;

fn fast_params() -> Argon2Params {
    Argon2Params {
        mem_kib: 1024,
        iterations: 1,
        parallelism: 1,
    }
}

fn sample_config(host: &str) -> AppConfig {
    let mut cfg = AppConfig::default();
    cfg.proxies.push(ProxyNode {
        id: "n1".into(),
        name: "Exit-One".into(),
        protocol: ProxyProtocol::Socks5,
        host: host.into(),
        port: 1080,
        username: None,
        password: None,
        cipher: None,
        tls_skip_verify: false,
        supports_udp: true,
        bind_nic_id: None,
        dns: Vec::new(),
        tags: vec![],
        latency_ms: None,
        healthy: false,
    });
    cfg.default_action = RuleAction::Proxy("n1".into());
    cfg
}

#[test]
fn envelope_roundtrip_random_salt_nonce_and_domain_separation() {
    let key = SessionKey::generate("correct horse battery staple", fast_params()).unwrap();
    assert_eq!(format!("{key:?}"), "SessionKey([REDACTED])");

    let plain = b"schema_version = 5\n# secret comment\n";
    let c1 = encrypt_bytes(plain, DocKind::Config, &key).unwrap();
    let c2 = encrypt_bytes(plain, DocKind::Config, &key).unwrap();
    assert!(is_encrypted_bytes(&c1));
    assert!(is_encrypted_bytes(&c2));
    assert_ne!(c1, c2, "each write must generate fresh file_salt and nonce");
    assert_eq!(inspect_params(&c1).unwrap(), fast_params());

    // Header bytes carry master_salt (28..60), file_salt (60..92), nonce (92..116).
    assert_eq!(&c1[28..60], &c2[28..60]);
    assert_ne!(&c1[60..92], &c2[60..92]);
    assert_ne!(&c1[92..116], &c2[92..116]);

    let d1 = decrypt_bytes(&c1, DocKind::Config, &key).unwrap();
    let d2 = decrypt_bytes(&c2, DocKind::Config, &key).unwrap();
    assert_eq!(&d1[..], plain);
    assert_eq!(&d2[..], plain);

    // Domain separation: Config envelope must not decrypt as Profile.
    assert_eq!(
        decrypt_bytes(&c1, DocKind::Profile, &key).unwrap_err(),
        CryptoError::AuthFailed
    );

    // Self-describing unlock via passphrase only.
    let (unlocked, derived) =
        unlock_from_bytes(&c1, DocKind::Config, "correct horse battery staple").unwrap();
    assert_eq!(&unlocked[..], plain);
    assert_eq!(derived.params(), fast_params());
    assert_eq!(
        unlock_from_bytes(&c1, DocKind::Config, "wrong passphrase").unwrap_err(),
        CryptoError::AuthFailed
    );
}

#[test]
fn bit_flip_and_truncation_are_rejected_without_touching_original() {
    let dir = tempfile::tempdir().unwrap();
    let store = PersistenceStore::new(dir.path());
    store.save_config(&sample_config("198.51.100.10")).unwrap();
    store
        .enable_encryption_with_params("my-strong-pw", fast_params())
        .unwrap();

    let cfg_path = dir.path().join("config.toml");
    let original = fs::read(&cfg_path).unwrap();
    assert!(original.starts_with(ENVELOPE_MAGIC));
    assert!(
        !original
            .windows(b"198.51.100.10".len())
            .any(|w| w == b"198.51.100.10"),
        "ciphertext must not leak plaintext host"
    );

    // Flip every critical section (header flags, params, master_salt, file_salt, nonce, body, tag).
    for idx in [6usize, 7, 8, 9, 13, 14, 28, 60, 92, 116, original.len() - 1] {
        let mut tampered = original.clone();
        tampered[idx] ^= 0x01;
        let locked = store.session_key();
        let res = locked.with_key(|k| decrypt_bytes(&tampered, DocKind::Config, k.unwrap()));
        assert!(res.is_err(), "bit-flip at byte {idx} must fail");
    }

    // Truncate at multiple offsets.
    for cut in [0usize, 3, 6, 20, 60, 116, original.len() - 1] {
        let truncated = &original[..cut];
        let res = unlock_from_bytes(truncated, DocKind::Config, "my-strong-pw");
        assert!(res.is_err(), "truncation to {cut} bytes must fail");
    }

    // Write a bit-flipped copy to disk and confirm unlock/load rejects while leaving file intact.
    let mut flipped = original.clone();
    let last = flipped.len() - 1;
    flipped[last] ^= 0x40;
    fs::write(&cfg_path, &flipped).unwrap();

    let fresh = PersistenceStore::new(dir.path());
    assert!(fresh.unlock("my-strong-pw").is_err());
    assert_eq!(fs::read(&cfg_path).unwrap(), flipped);
}

#[test]
fn enable_disable_and_backup_flow_preserve_data_and_never_downgrade() {
    let dir = tempfile::tempdir().unwrap();
    let store = PersistenceStore::new(dir.path());
    let lib = ProfileLibrary::with_session_key(dir.path(), store.session_key());

    // Create two revisions of config.toml so config.toml.bak exists.
    let cfg_v1 = sample_config("198.51.100.1");
    let cfg_v2 = sample_config("198.51.100.2");
    store.save_config(&cfg_v1).unwrap();
    store.save_config(&cfg_v2).unwrap();

    // Create a profile with two revisions so profiles/<id>.toml.bak exists.
    let profile_id = lib.create("Work", &cfg_v1.routing_profile("Work")).unwrap();
    lib.save(&profile_id, &cfg_v2.routing_profile("Work"))
        .unwrap();

    let cfg_path = dir.path().join("config.toml");
    let cfg_bak = dir.path().join("config.toml.bak");
    let prof_path = dir
        .path()
        .join("profiles")
        .join(format!("{profile_id}.toml"));
    let prof_bak = dir
        .path()
        .join("profiles")
        .join(format!("{profile_id}.toml.bak"));
    let orig_cfg_plain = fs::read(&cfg_path).unwrap();
    let orig_bak_plain = fs::read(&cfg_bak).unwrap();
    let orig_prof_plain = fs::read(&prof_path).unwrap();
    let orig_prof_bak_plain = fs::read(&prof_bak).unwrap();

    store
        .enable_encryption_with_params("vault-pass-1", fast_params())
        .unwrap();
    assert!(store.is_encrypted().unwrap());
    for path in [&cfg_path, &cfg_bak, &prof_path, &prof_bak] {
        let bytes = fs::read(path).unwrap();
        assert!(
            is_encrypted_bytes(&bytes),
            "{} should be encrypted",
            path.display()
        );
    }

    // Fresh handle without key cannot read or overwrite encrypted files.
    let locked = PersistenceStore::new(dir.path());
    assert!(locked.is_encrypted().unwrap());
    assert_eq!(
        locked
            .load_config_with_warning()
            .unwrap_err()
            .downcast_ref::<CryptoError>(),
        Some(&CryptoError::Locked)
    );
    assert_eq!(
        locked
            .save_config(&sample_config("203.0.113.99"))
            .unwrap_err()
            .downcast_ref::<CryptoError>(),
        Some(&CryptoError::Locked)
    );
    let enc_cfg_before = fs::read(&cfg_path).unwrap();
    let enc_bak_before = fs::read(&cfg_bak).unwrap();

    // Wrong passphrase leaves original and backup untouched.
    assert_eq!(
        locked
            .unlock("wrong-pass")
            .unwrap_err()
            .downcast_ref::<CryptoError>(),
        Some(&CryptoError::AuthFailed)
    );
    assert_eq!(
        locked
            .disable_encryption("wrong-pass")
            .unwrap_err()
            .downcast_ref::<CryptoError>(),
        Some(&CryptoError::AuthFailed)
    );
    assert_eq!(fs::read(&cfg_path).unwrap(), enc_cfg_before);
    assert_eq!(fs::read(&cfg_bak).unwrap(), enc_bak_before);

    // Correct passphrase unlocks both config and profiles seamlessly.
    let locked_lib = ProfileLibrary::with_session_key(dir.path(), locked.session_key());
    assert!(locked_lib.load(&profile_id).is_err());
    locked.unlock("vault-pass-1").unwrap();
    let loaded_cfg = locked.load_or_default().unwrap();
    assert_eq!(loaded_cfg.proxies[0].host, "198.51.100.2");
    assert_eq!(locked_lib.load(&profile_id).unwrap().name, "Work");

    // Saving while unlocked rotates encrypted previous config into encrypted .bak.
    let cfg_v3 = sample_config("198.51.100.3");
    locked.save_config(&cfg_v3).unwrap();
    assert!(is_encrypted_bytes(&fs::read(&cfg_path).unwrap()));
    assert_eq!(fs::read(&cfg_bak).unwrap(), enc_cfg_before);

    // Restore v2 before testing exact disable roundtrip against original plaintext.
    fs::write(&cfg_path, &enc_cfg_before).unwrap();
    fs::write(&cfg_bak, &enc_bak_before).unwrap();
    locked.disable_encryption("vault-pass-1").unwrap();
    assert!(!locked.is_encrypted().unwrap());
    assert!(!locked.session_key().is_set());
    assert_eq!(fs::read(&cfg_path).unwrap(), orig_cfg_plain);
    assert_eq!(fs::read(&cfg_bak).unwrap(), orig_bak_plain);
    assert_eq!(fs::read(&prof_path).unwrap(), orig_prof_plain);
    assert_eq!(fs::read(&prof_bak).unwrap(), orig_prof_bak_plain);
}

#[test]
fn encrypted_primary_never_falls_back_to_plaintext_backup_or_wrong_key() {
    let dir = tempfile::tempdir().unwrap();
    let store = PersistenceStore::new(dir.path());
    store.save_config(&sample_config("198.51.100.1")).unwrap();
    store
        .enable_encryption_with_params("pw-one", fast_params())
        .unwrap();

    // Plant a plaintext backup manually to simulate a downgrade attempt.
    let cfg_bak = dir.path().join("config.toml.bak");
    let plain_bak = toml::to_string_pretty(&sample_config("203.0.113.1")).unwrap();
    fs::write(&cfg_bak, plain_bak.as_bytes()).unwrap();

    // Locked read must fail with Locked (never read plaintext backup).
    let fresh = PersistenceStore::new(dir.path());
    assert_eq!(
        fresh
            .load_config_with_warning()
            .unwrap_err()
            .downcast_ref::<CryptoError>(),
        Some(&CryptoError::Locked)
    );
    // Tamper encrypted primary; even with a key, must NOT downgrade to plaintext backup.
    let cfg_path = dir.path().join("config.toml");
    let mut enc = fs::read(&cfg_path).unwrap();
    let last = enc.len() - 1;
    enc[last] ^= 0x80;
    fs::write(&cfg_path, &enc).unwrap();
    fresh
        .session_key()
        .set(SessionKey::generate("pw-one", fast_params()).unwrap());
    assert!(fresh.load_config_with_warning().is_err());
    assert_eq!(fs::read(&cfg_path).unwrap(), enc);
}

#[test]
fn corrupted_encrypted_primary_recovers_from_valid_encrypted_backup_read_only() {
    let dir = tempfile::tempdir().unwrap();
    let store = PersistenceStore::new(dir.path());
    store.save_config(&sample_config("198.51.100.1")).unwrap();
    store.save_config(&sample_config("198.51.100.2")).unwrap();
    store
        .enable_encryption_with_params("pw-backup", fast_params())
        .unwrap();

    let cfg_path = dir.path().join("config.toml");
    let mut broken = fs::read(&cfg_path).unwrap();
    let last = broken.len() - 1;
    broken[last] ^= 0x0f;
    fs::write(&cfg_path, &broken).unwrap();

    let fresh = PersistenceStore::new(dir.path());
    fresh.unlock("pw-backup").unwrap();
    let (cfg, warning) = fresh.load_config_with_warning().unwrap();
    assert!(warning.is_some());
    assert_eq!(cfg.proxies[0].host, "198.51.100.1");
    // Original corrupted primary stays untouched.
    assert_eq!(fs::read(&cfg_path).unwrap(), broken);
}

#[test]
fn change_passphrase_reencrypts_all_profiles_and_backups_consistently() {
    let dir = tempfile::tempdir().unwrap();
    let store = PersistenceStore::new(dir.path());
    let lib = ProfileLibrary::with_session_key(dir.path(), store.session_key());

    let c1 = sample_config("198.51.100.11");
    let c2 = sample_config("198.51.100.22");
    store.save_config(&c1).unwrap();
    store.save_config(&c2).unwrap();
    let pid = lib.create("Travel", &c1.routing_profile("Travel")).unwrap();
    lib.save(&pid, &c2.routing_profile("Travel")).unwrap();

    store
        .enable_encryption_with_params("old-pass", fast_params())
        .unwrap();
    let old_salt = fs::read(dir.path().join("config.toml")).unwrap()[28..60].to_vec();

    // Wrong current passphrase fails without changing anything.
    assert_eq!(
        store
            .change_passphrase_with_params("bad-old", "new-pass", fast_params())
            .unwrap_err()
            .downcast_ref::<CryptoError>(),
        Some(&CryptoError::AuthFailed)
    );
    assert_eq!(
        &fs::read(dir.path().join("config.toml")).unwrap()[28..60],
        old_salt.as_slice()
    );

    store
        .change_passphrase_with_params("old-pass", "new-pass", fast_params())
        .unwrap();
    let new_cfg_bytes = fs::read(dir.path().join("config.toml")).unwrap();
    let new_bak_bytes = fs::read(dir.path().join("config.toml.bak")).unwrap();
    let new_salt = new_cfg_bytes[28..60].to_vec();
    assert_ne!(old_salt, new_salt);
    assert_eq!(&new_bak_bytes[28..60], new_salt.as_slice());

    // Old passphrase must fail; new passphrase unlocks everything including backups.
    let fresh = PersistenceStore::new(dir.path());
    assert!(fresh.unlock("old-pass").is_err());
    fresh.unlock("new-pass").unwrap();
    let fresh_lib = ProfileLibrary::with_session_key(dir.path(), fresh.session_key());
    assert_eq!(
        fresh.load_or_default().unwrap().proxies[0].host,
        "198.51.100.22"
    );
    assert_eq!(
        fresh_lib.load(&pid).unwrap().proxies[0].host,
        "198.51.100.22"
    );

    // Verify encrypted backups also carry the new key.
    let bak_plain = fresh
        .session_key()
        .with_key(|k| decrypt_bytes(&new_bak_bytes, DocKind::Config, k.unwrap()))
        .unwrap();
    assert!(std::str::from_utf8(&bak_plain)
        .unwrap()
        .contains("198.51.100.11"));
    let prof_bak_bytes =
        fs::read(dir.path().join("profiles").join(format!("{pid}.toml.bak"))).unwrap();
    let prof_bak_plain = fresh
        .session_key()
        .with_key(|k| decrypt_bytes(&prof_bak_bytes, DocKind::Profile, k.unwrap()))
        .unwrap();
    assert!(std::str::from_utf8(&prof_bak_plain)
        .unwrap()
        .contains("198.51.100.11"));
}

#[test]
fn injected_failure_rolls_back_enable_change_and_disable_atomically() {
    let dir = tempfile::tempdir().unwrap();
    let store = PersistenceStore::new(dir.path());
    let lib = ProfileLibrary::with_session_key(dir.path(), store.session_key());

    let c1 = sample_config("198.51.100.1");
    let c2 = sample_config("198.51.100.2");
    store.save_config(&c1).unwrap();
    store.save_config(&c2).unwrap();
    let pid = lib.create("Home", &c1.routing_profile("Home")).unwrap();
    lib.save(&pid, &c2.routing_profile("Home")).unwrap();

    let paths = [
        dir.path().join("config.toml"),
        dir.path().join("config.toml.bak"),
        dir.path().join("profiles").join(format!("{pid}.toml")),
        dir.path().join("profiles").join(format!("{pid}.toml.bak")),
    ];
    let plain_snapshot: Vec<_> = paths.iter().map(|p| fs::read(p).unwrap()).collect();

    // Inject failure mid-way through enable (after config.toml and .bak were replaced).
    fail_next_migration_at(Some(2));
    assert!(store
        .enable_encryption_with_params("pw-atomic", fast_params())
        .is_err());
    assert!(!store.is_encrypted().unwrap());
    assert!(!store.session_key().is_set());
    for (path, before) in paths.iter().zip(&plain_snapshot) {
        assert_eq!(
            &fs::read(path).unwrap(),
            before,
            "rollback mismatch for {}",
            path.display()
        );
    }

    // Enable for real, snapshot ciphertext, then fail mid-way through change_passphrase.
    store
        .enable_encryption_with_params("pw-atomic", fast_params())
        .unwrap();
    let enc_snapshot: Vec<_> = paths.iter().map(|p| fs::read(p).unwrap()).collect();
    fail_next_migration_at(Some(2));
    assert!(store
        .change_passphrase_with_params("pw-atomic", "pw-next", fast_params())
        .is_err());
    for (path, before) in paths.iter().zip(&enc_snapshot) {
        assert_eq!(
            &fs::read(path).unwrap(),
            before,
            "change rollback mismatch for {}",
            path.display()
        );
    }

    // Fail mid-way through disable_encryption; all files must remain original ciphertext.
    fail_next_migration_at(Some(3));
    assert!(store.disable_encryption("pw-atomic").is_err());
    assert!(store.is_encrypted().unwrap());
    assert!(store.session_key().is_set());
    for (path, before) in paths.iter().zip(&enc_snapshot) {
        assert_eq!(
            &fs::read(path).unwrap(),
            before,
            "disable rollback mismatch for {}",
            path.display()
        );
    }

    // Cleanly still unlockable with original passphrase.
    let fresh = PersistenceStore::new(dir.path());
    fresh.unlock("pw-atomic").unwrap();
    assert_eq!(
        fresh.load_or_default().unwrap().proxies[0].host,
        "198.51.100.2"
    );
}

#[test]
fn locked_store_refuses_to_overwrite_encrypted_backup_with_plaintext() {
    let dir = tempfile::tempdir().unwrap();
    let store = PersistenceStore::new(dir.path());
    store.save_config(&sample_config("198.51.100.1")).unwrap();
    store
        .enable_encryption_with_params("pw-bak", fast_params())
        .unwrap();
    let encrypted_bak = fs::read(dir.path().join("config.toml")).unwrap();
    fs::write(dir.path().join("config.toml.bak"), &encrypted_bak).unwrap();

    // Replace primary with valid plaintext while creating a fresh locked store.
    let plain = toml::to_string_pretty(&sample_config("198.51.100.2")).unwrap();
    fs::write(dir.path().join("config.toml"), &plain).unwrap();
    let locked = PersistenceStore::new(dir.path());
    let err = locked
        .save_config(&sample_config("198.51.100.3"))
        .unwrap_err();
    assert_eq!(
        err.downcast_ref::<CryptoError>(),
        Some(&CryptoError::Locked)
    );
    assert_eq!(
        fs::read(dir.path().join("config.toml.bak")).unwrap(),
        encrypted_bak
    );
}

#[test]
fn pending_migration_marker_blocks_subsequent_migrations_and_clears_on_rollback() {
    let dir = tempfile::tempdir().unwrap();
    let store = PersistenceStore::new(dir.path());
    let lib = ProfileLibrary::with_session_key(dir.path(), store.session_key());
    let c1 = sample_config("198.51.100.10");
    lib.create("OnlyProfile", &c1.routing_profile("OnlyProfile"))
        .unwrap();

    // No config.toml existed beforehand: injected failure at index 1 must remove
    // the synthesized plaintext config.toml and clear the pending marker.
    fail_next_migration_at(Some(1));
    assert!(store
        .enable_encryption_with_params("pw-marker", fast_params())
        .is_err());
    assert!(!dir.path().join("config.toml").exists());
    assert!(!dir.path().join(".encryption-migration.pending").exists());

    // A stale pending marker left by a crashed migration must block new migrations.
    fs::write(
        dir.path().join(".encryption-migration.pending"),
        "op=rotate\n",
    )
    .unwrap();
    let err = store
        .enable_encryption_with_params("pw-marker", fast_params())
        .unwrap_err();
    assert_eq!(
        err.downcast_ref::<CryptoError>(),
        Some(&CryptoError::MigrationFailed)
    );
}

#[test]
fn unlock_falls_back_to_valid_encrypted_backup_on_invalid_header() {
    let dir = tempfile::tempdir().unwrap();
    let store = PersistenceStore::new(dir.path());
    store.save_config(&sample_config("198.51.100.5")).unwrap();
    store
        .enable_encryption_with_params("pw-hdr", fast_params())
        .unwrap();
    let good = fs::read(dir.path().join("config.toml")).unwrap();
    fs::write(dir.path().join("config.toml.bak"), &good).unwrap();
    // Truncate primary header so `unlock_from_bytes` returns InvalidHeader.
    fs::write(dir.path().join("config.toml"), b"PFENC\0\x01").unwrap();

    let fresh = PersistenceStore::new(dir.path());
    fresh.unlock("pw-hdr").unwrap();
    assert!(fresh.session_key().is_set());
}

#[test]
fn argon2_params_enforce_combined_cost_ceiling() {
    assert!(Argon2Params {
        mem_kib: 524_288,
        iterations: 64,
        parallelism: 16,
    }
    .validate()
    .is_err());
    assert!(Argon2Params {
        mem_kib: 262_144,
        iterations: 8,
        parallelism: 1,
    }
    .validate()
    .is_err());
    assert!(Argon2Params::DEFAULT.validate().is_ok());
}

#[test]
fn enable_encryption_on_fresh_dir_synthesizes_encrypted_default_config() {
    let dir = tempfile::tempdir().unwrap();
    let store = PersistenceStore::new(dir.path());
    assert!(!store.is_encrypted().unwrap());
    assert!(!dir.path().join("config.toml").exists());

    store
        .enable_encryption_with_params("fresh-vault-pw", fast_params())
        .unwrap();
    let cfg_path = dir.path().join("config.toml");
    assert!(cfg_path.exists());
    assert!(is_encrypted_bytes(&fs::read(&cfg_path).unwrap()));
    assert!(!dir.path().join(".encryption-migration.pending").exists());

    let fresh = PersistenceStore::new(dir.path());
    assert!(fresh.is_encrypted().unwrap());
    fresh.unlock("fresh-vault-pw").unwrap();
    let cfg = fresh.load_or_default().unwrap();
    assert_eq!(
        toml::to_string(&cfg).unwrap(),
        toml::to_string(&AppConfig::default()).unwrap()
    );

    fresh.disable_encryption("fresh-vault-pw").unwrap();
    let plain = fs::read_to_string(&cfg_path).unwrap();
    assert!(toml::from_str::<toml::Table>(&plain).is_ok());
}

#[test]
fn enable_encryption_allows_corrupt_backup_when_primary_is_valid_and_rejects_corrupt_primary() {
    let dir = tempfile::tempdir().unwrap();
    let store = PersistenceStore::new(dir.path());
    store.save_config(&sample_config("198.51.100.7")).unwrap();
    let bak_path = dir.path().join("config.toml.bak");
    let corrupt_bak = b"partial = {{{ leaked-secret-token";
    fs::write(&bak_path, corrupt_bak).unwrap();

    // Healthy primary + corrupt `.bak` must succeed and seal `.bak` verbatim.
    store
        .enable_encryption_with_params("bak-corrupt-pw", fast_params())
        .unwrap();
    let enc_bak = fs::read(&bak_path).unwrap();
    assert!(is_encrypted_bytes(&enc_bak));
    assert!(!enc_bak
        .windows(b"leaked-secret-token".len())
        .any(|w| w == b"leaked-secret-token"));

    // Disable restores exact original bytes of the corrupt backup.
    store.disable_encryption("bak-corrupt-pw").unwrap();
    assert_eq!(fs::read(&bak_path).unwrap(), corrupt_bak);

    // Re-enable, then save a new config: valid encrypted primary rotates cleanly over corrupt `.bak`.
    store
        .enable_encryption_with_params("bak-corrupt-pw", fast_params())
        .unwrap();
    store.save_config(&sample_config("198.51.100.8")).unwrap();
    let fresh = PersistenceStore::new(dir.path());
    fresh.unlock("bak-corrupt-pw").unwrap();
    assert_eq!(
        fresh.load_or_default().unwrap().proxies[0].host,
        "198.51.100.8"
    );

    // Corrupt primary plaintext must still be refused without creating a pending marker.
    let bad_dir = tempfile::tempdir().unwrap();
    let bad_store = PersistenceStore::new(bad_dir.path());
    fs::write(bad_dir.path().join("config.toml"), "broken = {{{").unwrap();
    assert!(bad_store
        .enable_encryption_with_params("pw", fast_params())
        .is_err());
    assert!(!bad_dir
        .path()
        .join(".encryption-migration.pending")
        .exists());
}

#[test]
fn profile_library_protects_encrypted_backup_and_keeps_mutations_encrypted() {
    let dir = tempfile::tempdir().unwrap();
    let store = PersistenceStore::new(dir.path());
    let lib = ProfileLibrary::with_session_key(dir.path(), store.session_key());
    store.save_config(&sample_config("198.51.100.1")).unwrap();
    store
        .enable_encryption_with_params("prof-vault", fast_params())
        .unwrap();

    // Create, rename, TOML edit, and delete while encrypted.
    let pid = lib
        .create(
            "Alpha",
            &sample_config("198.51.100.42").routing_profile("Alpha"),
        )
        .unwrap();
    let p_path = dir.path().join("profiles").join(format!("{pid}.toml"));
    let p_bak = dir.path().join("profiles").join(format!("{pid}.toml.bak"));
    assert!(is_encrypted_bytes(&fs::read(&p_path).unwrap()));

    lib.rename(&pid, "Beta").unwrap();
    assert!(is_encrypted_bytes(&fs::read(&p_path).unwrap()));
    assert!(is_encrypted_bytes(&fs::read(&p_bak).unwrap()));

    let raw = lib.read_raw_toml(&pid).unwrap();
    let edited = raw.replace("198.51.100.42", "203.0.113.77");
    lib.save_raw_toml(&pid, &edited).unwrap();
    let enc_bytes = fs::read(&p_path).unwrap();
    assert!(is_encrypted_bytes(&enc_bytes));
    assert!(is_encrypted_bytes(&fs::read(&p_bak).unwrap()));
    assert!(!enc_bytes
        .windows(b"203.0.113.77".len())
        .any(|w| w == b"203.0.113.77"));

    // Plant plaintext primary next to encrypted `.bak`; locked store must refuse overwrite.
    let enc_bak_snapshot = fs::read(&p_bak).unwrap();
    fs::write(&p_path, &edited).unwrap();
    let locked_lib = ProfileLibrary::new(dir.path());
    let err = locked_lib.save_raw_toml(&pid, &raw).unwrap_err();
    assert_eq!(
        err.downcast_ref::<CryptoError>(),
        Some(&CryptoError::Locked)
    );
    assert_eq!(fs::read(&p_bak).unwrap(), enc_bak_snapshot);

    // Delete removes both encrypted profile and encrypted `.bak`.
    lib.delete(&pid).unwrap();
    assert!(!p_path.exists());
    assert!(!p_bak.exists());
}

#[test]
fn sync_parent_dir_failure_rolls_back_the_persisted_file_too() {
    let dir = tempfile::tempdir().unwrap();
    let store = PersistenceStore::new(dir.path());
    let lib = ProfileLibrary::with_session_key(dir.path(), store.session_key());

    let c1 = sample_config("198.51.100.1");
    let c2 = sample_config("198.51.100.2");
    store.save_config(&c1).unwrap();
    store.save_config(&c2).unwrap();
    let pid = lib.create("SyncRb", &c1.routing_profile("SyncRb")).unwrap();
    lib.save(&pid, &c2.routing_profile("SyncRb")).unwrap();

    let paths = [
        dir.path().join("config.toml"),
        dir.path().join("config.toml.bak"),
        dir.path().join("profiles").join(format!("{pid}.toml")),
        dir.path().join("profiles").join(format!("{pid}.toml.bak")),
    ];
    let plain_snapshot: Vec<_> = paths.iter().map(|p| fs::read(p).unwrap()).collect();

    // Fail parent-dir fsync on index 0 (the first persisted file) and index 2:
    // the file whose sync failed must itself be rolled back, not left encrypted.
    for fail_idx in [0usize, 2usize] {
        fail_next_migration_sync_at(Some(fail_idx));
        let err = store
            .enable_encryption_with_params("pw-sync-rb", fast_params())
            .unwrap_err();
        assert_eq!(
            err.downcast_ref::<CryptoError>(),
            Some(&CryptoError::MigrationFailed)
        );
        assert!(!store.is_encrypted().unwrap());
        assert!(!store.session_key().is_set());
        assert!(!dir.path().join(".encryption-migration.pending").exists());
        for (path, before) in paths.iter().zip(&plain_snapshot) {
            assert_eq!(
                &fs::read(path).unwrap(),
                before,
                "sync failure at {fail_idx} left {} unrolled",
                path.display()
            );
        }
    }

    // Newly synthesized config.toml must also be removed if its sync fails.
    let fresh_dir = tempfile::tempdir().unwrap();
    let fresh_store = PersistenceStore::new(fresh_dir.path());
    fail_next_migration_sync_at(Some(0));
    assert!(fresh_store
        .enable_encryption_with_params("pw-synth", fast_params())
        .is_err());
    assert!(!fresh_dir.path().join("config.toml").exists());
    assert!(!fresh_dir
        .path()
        .join(".encryption-migration.pending")
        .exists());

    // Enable for real, then verify rotate and disable also roll back on sync failure.
    store
        .enable_encryption_with_params("pw-sync-rb", fast_params())
        .unwrap();
    let enc_snapshot: Vec<_> = paths.iter().map(|p| fs::read(p).unwrap()).collect();
    fail_next_migration_sync_at(Some(2));
    assert!(store
        .change_passphrase_with_params("pw-sync-rb", "pw-next", fast_params())
        .is_err());
    for (path, before) in paths.iter().zip(&enc_snapshot) {
        assert_eq!(&fs::read(path).unwrap(), before);
    }
    fail_next_migration_sync_at(Some(3));
    assert!(store.disable_encryption("pw-sync-rb").is_err());
    for (path, before) in paths.iter().zip(&enc_snapshot) {
        assert_eq!(&fs::read(path).unwrap(), before);
    }
}

#[test]
fn marker_cleanup_failure_after_commit_still_updates_session_key() {
    let dir = tempfile::tempdir().unwrap();
    let store = PersistenceStore::new(dir.path());
    store.save_config(&sample_config("198.51.100.1")).unwrap();
    let marker = dir.path().join(".encryption-migration.pending");

    // Enable: marker removal fails after all files are persisted -> commit succeeds
    // and in-memory session_key is installed so subsequent loads/saves work.
    fail_next_marker_remove(true);
    store
        .enable_encryption_with_params("pw-clean-1", fast_params())
        .unwrap();
    assert!(store.session_key().is_set());
    assert!(store.is_encrypted().unwrap());
    assert_eq!(
        store.load_or_default().unwrap().proxies[0].host,
        "198.51.100.1"
    );
    store.save_config(&sample_config("198.51.100.2")).unwrap();
    // Clear the simulated leftover marker before testing the next migration.
    let _ = fs::remove_file(&marker);

    // Rotate: marker removal fails after commit -> session_key updates to new key.
    fail_next_marker_remove(true);
    store
        .change_passphrase_with_params("pw-clean-1", "pw-clean-2", fast_params())
        .unwrap();
    assert!(store.session_key().is_set());
    assert_eq!(
        store.load_or_default().unwrap().proxies[0].host,
        "198.51.100.2"
    );
    store.save_config(&sample_config("198.51.100.3")).unwrap();
    let _ = fs::remove_file(&marker);

    // Disable: marker removal fails after commit -> session_key is cleared in sync with disk.
    fail_next_marker_remove(true);
    store.disable_encryption("pw-clean-2").unwrap();
    assert!(!store.session_key().is_set());
    assert!(!store.is_encrypted().unwrap());
    assert_eq!(
        store.load_or_default().unwrap().proxies[0].host,
        "198.51.100.3"
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let dir_meta = fs::metadata(dir.path()).unwrap();
        let cfg_meta = fs::metadata(dir.path().join("config.toml")).unwrap();
        assert_eq!(cfg_meta.uid(), dir_meta.uid());
        assert_eq!(cfg_meta.permissions().mode() & 0o077, 0);
    }
}

#[test]
fn encrypted_primary_decrypting_to_corrupt_toml_never_falls_back_to_plaintext_backup() {
    let dir = tempfile::tempdir().unwrap();
    let store = PersistenceStore::new(dir.path());
    store.save_config(&sample_config("198.51.100.1")).unwrap();
    store.save_config(&sample_config("198.51.100.2")).unwrap();
    store
        .enable_encryption_with_params("pw-corrupt", fast_params())
        .unwrap();

    let cfg_path = dir.path().join("config.toml");
    let bak_path = dir.path().join("config.toml.bak");
    let valid_enc_bak = fs::read(&bak_path).unwrap();

    // Encrypt corrupt TOML under the valid active session key so AEAD passes
    // and TOML decoding returns `Corrupt`.
    let corrupt_enc = store
        .session_key()
        .with_key(|k| encrypt_bytes(b"[broken = {{{", DocKind::Config, k.unwrap()))
        .unwrap();
    fs::write(&cfg_path, &corrupt_enc).unwrap();

    // Plant a valid plaintext backup: must fail closed and never load plaintext.
    let plain_bak = toml::to_string_pretty(&sample_config("203.0.113.9")).unwrap();
    fs::write(&bak_path, plain_bak.as_bytes()).unwrap();
    let err = store.load_config_with_warning().unwrap_err();
    assert_eq!(
        err.downcast_ref::<CryptoError>(),
        Some(&CryptoError::AuthFailed)
    );

    // With a valid encrypted backup under the same session key, recovery succeeds.
    fs::write(&bak_path, &valid_enc_bak).unwrap();
    let (cfg, warning) = store.load_config_with_warning().unwrap();
    assert!(warning.is_some());
    assert_eq!(cfg.proxies[0].host, "198.51.100.1");

    // An encrypted primary decrypting to a future schema must NOT roll back to
    // the older encrypted backup.
    let future_enc = store
        .session_key()
        .with_key(|k| encrypt_bytes(b"schema_version = 999\n", DocKind::Config, k.unwrap()))
        .unwrap();
    fs::write(&cfg_path, &future_enc).unwrap();
    let err = store.load_config_with_warning().unwrap_err();
    assert_eq!(
        err.downcast_ref::<crate::issue::Issue>(),
        Some(&crate::issue::Issue::FutureVersion)
    );
}

#[test]
fn profile_sync_respects_encrypted_backup_when_primary_is_missing_or_plaintext() {
    let dir = tempfile::tempdir().unwrap();
    let store = PersistenceStore::new(dir.path());
    let lib = ProfileLibrary::with_session_key(dir.path(), store.session_key());

    let c1 = sample_config("198.51.100.1");
    let c2 = sample_config("198.51.100.2");
    store.save_config(&c1).unwrap();
    let pid = lib
        .create("SyncEnc", &c1.routing_profile("SyncEnc"))
        .unwrap();
    lib.save(&pid, &c2.routing_profile("SyncEnc")).unwrap();
    store
        .enable_encryption_with_params("pw-sync-bak", fast_params())
        .unwrap();

    let p_path = dir.path().join("profiles").join(format!("{pid}.toml"));
    let p_bak = dir.path().join("profiles").join(format!("{pid}.toml.bak"));
    assert!(is_encrypted_bytes(&fs::read(&p_bak).unwrap()));
    let routing = c2.routing_profile("SyncEnc");

    // 1. Missing primary + encrypted `.bak`: locked sync must fail with Locked
    //    without recreating a plaintext file.
    fs::remove_file(&p_path).unwrap();
    let locked_lib = ProfileLibrary::new(dir.path());
    let err = locked_lib.sync(&pid, &routing).unwrap_err();
    assert_eq!(
        err.downcast_ref::<CryptoError>(),
        Some(&CryptoError::Locked)
    );
    assert!(!p_path.exists());

    // 2. Missing primary + encrypted `.bak` under wrong session key: fails AuthFailed.
    let wrong_store = PersistenceStore::new(dir.path());
    wrong_store
        .session_key()
        .set(SessionKey::generate("different-pw", fast_params()).unwrap());
    let wrong_lib = ProfileLibrary::with_session_key(dir.path(), wrong_store.session_key());
    let err = wrong_lib.sync(&pid, &routing).unwrap_err();
    assert_eq!(
        err.downcast_ref::<CryptoError>(),
        Some(&CryptoError::AuthFailed)
    );
    assert!(!p_path.exists());

    // 3. Missing primary + encrypted `.bak` under the matching session key:
    //    recreates an encrypted primary cleanly.
    lib.sync(&pid, &routing).unwrap();
    assert!(is_encrypted_bytes(&fs::read(&p_path).unwrap()));

    // 4. Plaintext primary planted next to encrypted `.bak`: sync refuses both
    //    when locked (Locked) and when unlocked (AuthFailed).
    let plain_toml = crate::encode_profile_toml(&routing).unwrap();
    fs::write(&p_path, plain_toml.as_bytes()).unwrap();
    let err = locked_lib.sync(&pid, &routing).unwrap_err();
    assert_eq!(
        err.downcast_ref::<CryptoError>(),
        Some(&CryptoError::Locked)
    );
    let err = lib.sync(&pid, &routing).unwrap_err();
    assert_eq!(
        err.downcast_ref::<CryptoError>(),
        Some(&CryptoError::AuthFailed)
    );
}
