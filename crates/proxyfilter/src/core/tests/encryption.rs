use super::*;
use crate::problem::Problem;
use proxyfilter_core::is_encrypted_bytes;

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
