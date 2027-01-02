//! Atomic enable, disable, unlock, and passphrase-rotation migrations spanning
//! `config.toml`, `config.toml.bak`, and `profiles/*.toml(.bak)`.

use super::crypto::{
    decrypt_bytes, encrypt_bytes, is_encrypted_bytes, unlock_from_bytes, validate_passphrase,
    Argon2Params, CryptoError, DocKind, SessionKey, MAX_ENCRYPTED_BYTES,
};
use super::native::decode_toml;
use super::storage::{atomic_write, backup_path, read, ACCESS};
use super::{AppConfig, PersistenceStore, MAX_PROFILE_BYTES};
use crate::profiles::library_access_lock;
use anyhow::{anyhow, ensure, Context, Result};
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;
use zeroize::Zeroizing;

#[cfg(test)]
thread_local! {
    static FAIL_AT_COMMIT_INDEX: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    static FAIL_AT_POST_PERSIST_INDEX: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Inject a simulated failure immediately before persisting staged file `index`
/// during the current thread's next encryption migration.
#[cfg(test)]
pub(crate) fn fail_next_migration_at(index: Option<usize>) {
    FAIL_AT_COMMIT_INDEX.with(|slot| slot.set(index));
}

/// Inject a simulated post-persist failure (after `temp.persist(&path)` succeeded)
/// at staged file `index` during the current thread's next encryption migration.
#[cfg(test)]
pub(crate) fn fail_next_post_persist_at(index: Option<usize>) {
    FAIL_AT_POST_PERSIST_INDEX.with(|slot| slot.set(index));
}

fn check_injected_post_persist_failure(index: usize) -> Result<()> {
    #[cfg(test)]
    {
        let hit = FAIL_AT_POST_PERSIST_INDEX.with(|slot| {
            if slot.get() == Some(index) {
                slot.set(None);
                true
            } else {
                false
            }
        });
        if hit {
            return Err(anyhow!(
                "injected post-persist directory sync failure at index {index}"
            ));
        }
    }
    let _ = index;
    Ok(())
}

fn check_injected_failure(index: usize) -> Result<()> {
    #[cfg(test)]
    {
        let hit = FAIL_AT_COMMIT_INDEX.with(|slot| {
            if slot.get() == Some(index) {
                slot.set(None);
                true
            } else {
                false
            }
        });
        if hit {
            return Err(anyhow!(
                "injected migration commit failure at index {index}"
            ));
        }
    }
    let _ = index;
    Ok(())
}

struct TargetFile {
    path: PathBuf,
    kind: DocKind,
    /// Original file bytes on disk, or `None` for a newly synthesized default file.
    original: Option<Zeroizing<Vec<u8>>>,
    payload: Zeroizing<Vec<u8>>,
}

struct StagedFile {
    path: PathBuf,
    temp: NamedTempFile,
    original: Option<Zeroizing<Vec<u8>>>,
}

fn migration_marker_path(config_path: &Path) -> PathBuf {
    config_path.with_file_name(".encryption-migration.pending")
}

fn sync_parent_dir(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::File::open(dir)?.sync_all()?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

fn ensure_no_pending_migration(config_path: &Path) -> Result<()> {
    if migration_marker_path(config_path).exists() {
        return Err(
            anyhow!("检测到未完成或回滚失败的加密迁移标记，请先人工核验配置文件后再试")
                .context(CryptoError::MigrationFailed),
        );
    }
    Ok(())
}

fn collect_targets(config_path: &Path) -> Result<Vec<TargetFile>> {
    let mut targets = Vec::new();
    for path in [config_path.to_path_buf(), backup_path(config_path)] {
        if let Some(bytes) = read(&path, MAX_ENCRYPTED_BYTES)? {
            let payload = Zeroizing::new(bytes);
            targets.push(TargetFile {
                path,
                kind: DocKind::Config,
                original: Some(payload.clone()),
                payload,
            });
        }
    }
    let profiles_dir = config_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .join("profiles");
    let entries = match fs::read_dir(&profiles_dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(targets),
        Err(err) => return Err(err.into()),
    };
    let mut profile_paths = Vec::new();
    for entry in entries {
        let path = entry?.path();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if !name.ends_with(".toml") && !name.ends_with(".toml.bak") {
            continue;
        }
        profile_paths.push(path);
    }
    // Deterministic ordering keeps commit/rollback and tests reproducible.
    profile_paths.sort();
    for path in profile_paths {
        if let Some(bytes) = read(&path, MAX_ENCRYPTED_BYTES)? {
            let payload = Zeroizing::new(bytes);
            targets.push(TargetFile {
                path,
                kind: DocKind::Profile,
                original: Some(payload.clone()),
                payload,
            });
        }
    }
    Ok(targets)
}

fn stage_file(path: &Path, new_bytes: &[u8]) -> Result<NamedTempFile> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    super::storage::create_folder(dir)?;
    ensure!(!path.is_symlink(), "不允许写入符号链接");
    let mut temp = NamedTempFile::new_in(dir)?;
    super::storage::give_to_folder_owner(temp.as_file(), dir);
    temp.write_all(new_bytes)?;
    temp.as_file().sync_all()?;
    Ok(temp)
}

/// Persist staged temp files with a crash-detection marker and parent-dir fsync;
/// if any persist fails, restore every replaced file (or remove newly created ones)
/// and surface any rollback failure explicitly.
fn commit_staged(config_path: &Path, op: &str, staged: Vec<StagedFile>) -> Result<()> {
    ensure_no_pending_migration(config_path)?;
    let marker = migration_marker_path(config_path);
    let marker_body = format!("op={op}\ncount={}\n", staged.len());
    atomic_write(&marker, marker_body.as_bytes()).context(CryptoError::MigrationFailed)?;
    let _ = sync_parent_dir(&marker);

    let mut replaced: Vec<(PathBuf, Option<Zeroizing<Vec<u8>>>)> = Vec::new();
    for (idx, item) in staged.into_iter().enumerate() {
        let StagedFile {
            path,
            temp,
            original,
        } = item;
        let persist_res = check_injected_failure(idx)
            .and_then(|()| temp.persist(&path).map(drop).map_err(|e| anyhow!(e.error)));
        let post_res = match persist_res {
            Ok(_) => {
                replaced.push((path.clone(), original));
                check_injected_post_persist_failure(idx).and_then(|()| sync_parent_dir(&path))
            }
            Err(err) => Err(err),
        };
        if let Err(err) = post_res {
            let mut rollback_failures = Vec::new();
            for (prev_path, prev_bytes) in replaced.into_iter().rev() {
                let res = match prev_bytes {
                    Some(bytes) => {
                        atomic_write(&prev_path, &bytes).and_then(|()| sync_parent_dir(&prev_path))
                    }
                    None => match fs::remove_file(&prev_path) {
                        Ok(()) => sync_parent_dir(&prev_path),
                        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
                        Err(e) => Err(e.into()),
                    },
                };
                if let Err(rb_err) = res {
                    rollback_failures.push(format!("{}: {rb_err}", prev_path.display()));
                }
            }
            if rollback_failures.is_empty() {
                if let Err(rm_err) = fs::remove_file(&marker) {
                    if rm_err.kind() != ErrorKind::NotFound {
                        return Err(err
                            .context(format!(
                                "rollback succeeded but failed to clear migration marker: {rm_err}"
                            ))
                            .context(CryptoError::MigrationFailed));
                    }
                }
                let _ = sync_parent_dir(&marker);
                return Err(err.context(CryptoError::MigrationFailed));
            }
            // Keep the pending marker on disk so subsequent migrations refuse to
            // overwrite a partially rolled-back directory.
            return Err(err
                .context(format!(
                    "rollback failed for {} file(s): {}",
                    rollback_failures.len(),
                    rollback_failures.join("; ")
                ))
                .context(CryptoError::MigrationFailed));
        }
    }
    // Every target file is now committed on disk; clean up the marker best-effort
    // so callers always advance their in-memory session key in lockstep with disk.
    let _ = fs::remove_file(&marker);
    let _ = sync_parent_dir(&marker);
    Ok(())
}

fn encrypt_and_verify(
    plaintext: &[u8],
    kind: DocKind,
    key: &SessionKey,
) -> Result<Zeroizing<Vec<u8>>> {
    let ciphertext = Zeroizing::new(encrypt_bytes(plaintext, kind, key)?);
    let check = decrypt_bytes(&ciphertext, kind, key)?;
    if check.as_slice() != plaintext {
        return Err(CryptoError::MigrationFailed.into());
    }
    Ok(ciphertext)
}

impl PersistenceStore {
    /// Returns `true` if either `config.toml` or `config.toml.bak` is an
    /// encrypted envelope. Never modifies disk state.
    pub fn is_encrypted(&self) -> Result<bool> {
        let _guard = ACCESS.lock();
        self.is_encrypted_locked()
    }

    pub(super) fn is_encrypted_locked(&self) -> Result<bool> {
        let primary = read(&self.config_path, MAX_ENCRYPTED_BYTES)?;
        if primary.as_deref().is_some_and(is_encrypted_bytes) {
            return Ok(true);
        }
        let bak_path = backup_path(&self.config_path);
        match read(&bak_path, MAX_ENCRYPTED_BYTES) {
            Ok(Some(bytes)) if is_encrypted_bytes(&bytes) => Ok(true),
            Ok(_) => Ok(false),
            // If primary exists and is readable plaintext, an unreadable/non-regular
            // backup (for example a directory obstacle) is not an encrypted backup.
            Err(_) if primary.is_some() => Ok(false),
            Err(err) => Err(err),
        }
    }

    /// Derive and install the in-memory session key by verifying decryption of
    /// `config.toml` (or `config.toml.bak` when primary is missing, lacks the
    /// encrypted envelope prefix, or has a corrupted header/body).
    /// Fails with [`CryptoError::AuthFailed`] on wrong passphrase without touching disk.
    pub fn unlock(&self, passphrase: &str) -> Result<()> {
        validate_passphrase(passphrase)?;
        let _guard = ACCESS.lock();
        let primary = read(&self.config_path, MAX_ENCRYPTED_BYTES)?;
        if let Some(bytes) = primary.as_deref() {
            if is_encrypted_bytes(bytes) {
                match unlock_from_bytes(bytes, DocKind::Config, passphrase) {
                    Ok((_, key)) => {
                        self.session_key.set(key);
                        return Ok(());
                    }
                    Err(CryptoError::AuthFailed | CryptoError::InvalidHeader) => {
                        // Also try an encrypted backup with the same passphrase in case
                        // primary was corrupted or truncated on disk; a wrong passphrase fails both.
                        if let Ok(Some(bak)) =
                            read(&backup_path(&self.config_path), MAX_ENCRYPTED_BYTES)
                        {
                            if is_encrypted_bytes(&bak) {
                                if let Ok((_, key)) =
                                    unlock_from_bytes(&bak, DocKind::Config, passphrase)
                                {
                                    self.session_key.set(key);
                                    return Ok(());
                                }
                            }
                        }
                        return Err(CryptoError::AuthFailed.into());
                    }
                    Err(err) => return Err(err.into()),
                }
            }
        }
        match read(&backup_path(&self.config_path), MAX_ENCRYPTED_BYTES) {
            Ok(Some(bak)) if is_encrypted_bytes(&bak) => {
                let (_, key) = unlock_from_bytes(&bak, DocKind::Config, passphrase)?;
                self.session_key.set(key);
                return Ok(());
            }
            Ok(_) => {}
            Err(_) if primary.is_some() => {}
            Err(err) => return Err(err),
        }
        Err(CryptoError::NotEncrypted.into())
    }

    /// Enable passphrase encryption using OWASP-aligned default Argon2id parameters.
    pub fn enable_encryption(&self, passphrase: &str) -> Result<()> {
        self.enable_encryption_with_params(passphrase, Argon2Params::DEFAULT)
    }

    /// Atomically migrate `config.toml`, its backup, and every profile file (plus
    /// profile backups) from plaintext to encrypted envelopes. Every ciphertext is
    /// verified by decryption before any original file is replaced.
    pub fn enable_encryption_with_params(
        &self,
        passphrase: &str,
        params: Argon2Params,
    ) -> Result<()> {
        validate_passphrase(passphrase)?;
        params.validate()?;
        let _cfg_guard = ACCESS.lock();
        let _prof_guard = library_access_lock();
        ensure_no_pending_migration(&self.config_path)?;
        if self.is_encrypted_locked()? {
            return Err(CryptoError::AlreadyEncrypted.into());
        }
        let mut targets = collect_targets(&self.config_path)?;
        if targets.iter().any(|t| is_encrypted_bytes(&t.payload)) {
            return Err(CryptoError::AlreadyEncrypted.into());
        }
        // Validate the primary config when present (or backup when primary is missing)
        // so corrupt live plaintext is never sealed over, while a stale corrupt `.bak`
        // still gets encrypted verbatim without blocking encryption or leaking plaintext.
        let primary_cfg = targets.iter().find(|t| t.path == self.config_path);
        let bak_path = backup_path(&self.config_path);
        let cfg_to_validate = primary_cfg.or_else(|| targets.iter().find(|t| t.path == bak_path));
        if let Some(cfg_target) = cfg_to_validate {
            let text = std::str::from_utf8(&cfg_target.payload)
                .map_err(|_| CryptoError::MigrationFailed)?;
            decode_toml(text)?;
        }
        if targets.iter().all(|t| t.kind != DocKind::Config) {
            let default_text = toml::to_string_pretty(&AppConfig::default())
                .map_err(|_| anyhow!("配置无法保存为 TOML"))?;
            targets.insert(
                0,
                TargetFile {
                    path: self.config_path.clone(),
                    kind: DocKind::Config,
                    original: None,
                    payload: Zeroizing::new(default_text.into_bytes()),
                },
            );
        }
        for target in &targets {
            if target.payload.len() > MAX_PROFILE_BYTES {
                return Err(CryptoError::MigrationFailed.into());
            }
        }

        let new_key = SessionKey::generate(passphrase, params)?;
        let mut staged = Vec::with_capacity(targets.len());
        for target in targets {
            let ciphertext = encrypt_and_verify(&target.payload, target.kind, &new_key)?;
            let temp =
                stage_file(&target.path, &ciphertext).context(CryptoError::MigrationFailed)?;
            staged.push(StagedFile {
                path: target.path,
                temp,
                original: target.original,
            });
        }
        commit_staged(&self.config_path, "enable", staged)?;
        self.session_key.set(new_key);
        // Looked-up addresses name the servers. They can be asked for again,
        // so drop the plaintext copy instead of migrating it.
        let _ = std::fs::remove_file(self.config_path.with_file_name("ip_places.json"));
        Ok(())
    }

    /// Confirm `current_passphrase`, decrypt every encrypted file in memory, and
    /// atomically migrate `config.toml`, backups, and profiles back to plaintext.
    pub fn disable_encryption(&self, current_passphrase: &str) -> Result<()> {
        validate_passphrase(current_passphrase)?;
        let _cfg_guard = ACCESS.lock();
        let _prof_guard = library_access_lock();
        ensure_no_pending_migration(&self.config_path)?;
        if !self.is_encrypted_locked()? {
            return Err(CryptoError::NotEncrypted.into());
        }
        let targets = collect_targets(&self.config_path)?;
        let verified_key =
            verify_passphrase_against_targets(&targets, &self.config_path, current_passphrase)?;
        let mut staged = Vec::with_capacity(targets.len());
        for target in targets {
            if !is_encrypted_bytes(&target.payload) {
                continue;
            }
            let plaintext = decrypt_bytes(&target.payload, target.kind, &verified_key)?;
            let temp =
                stage_file(&target.path, &plaintext).context(CryptoError::MigrationFailed)?;
            staged.push(StagedFile {
                path: target.path,
                temp,
                original: target.original,
            });
        }
        commit_staged(&self.config_path, "disable", staged)?;
        self.session_key.clear();
        Ok(())
    }

    /// Re-encrypt `config.toml`, backups, and all profile files (plus backups)
    /// under a new passphrase using default Argon2id parameters.
    pub fn change_passphrase(&self, current_passphrase: &str, new_passphrase: &str) -> Result<()> {
        self.change_passphrase_with_params(
            current_passphrase,
            new_passphrase,
            Argon2Params::DEFAULT,
        )
    }

    /// Re-encrypt all managed configuration/profile files and backups atomically
    /// under a fresh salt and `new_params`. On any failure, originals stay intact.
    pub fn change_passphrase_with_params(
        &self,
        current_passphrase: &str,
        new_passphrase: &str,
        new_params: Argon2Params,
    ) -> Result<()> {
        validate_passphrase(current_passphrase)?;
        validate_passphrase(new_passphrase)?;
        new_params.validate()?;
        let _cfg_guard = ACCESS.lock();
        let _prof_guard = library_access_lock();
        ensure_no_pending_migration(&self.config_path)?;
        if !self.is_encrypted_locked()? {
            return Err(CryptoError::NotEncrypted.into());
        }
        let targets = collect_targets(&self.config_path)?;
        let old_key =
            verify_passphrase_against_targets(&targets, &self.config_path, current_passphrase)?;

        // Decrypt every file before deriving the new key or staging any writes.
        let mut decrypted = Vec::with_capacity(targets.len());
        for target in targets {
            let plain = if is_encrypted_bytes(&target.payload) {
                decrypt_bytes(&target.payload, target.kind, &old_key)?
            } else {
                if target.payload.len() > MAX_PROFILE_BYTES {
                    return Err(CryptoError::MigrationFailed.into());
                }
                Zeroizing::new(target.payload.to_vec())
            };
            decrypted.push((target, plain));
        }

        let new_key = SessionKey::generate(new_passphrase, new_params)?;
        let mut staged = Vec::with_capacity(decrypted.len());
        for (target, plain) in decrypted {
            let ciphertext = encrypt_and_verify(&plain, target.kind, &new_key)?;
            let temp =
                stage_file(&target.path, &ciphertext).context(CryptoError::MigrationFailed)?;
            staged.push(StagedFile {
                path: target.path,
                temp,
                original: target.original,
            });
        }
        commit_staged(&self.config_path, "rotate", staged)?;
        self.session_key.set(new_key);
        Ok(())
    }
}

fn verify_passphrase_against_targets(
    targets: &[TargetFile],
    config_path: &Path,
    passphrase: &str,
) -> Result<SessionKey> {
    let bak = backup_path(config_path);
    let primary = targets
        .iter()
        .find(|t| t.path == config_path && is_encrypted_bytes(&t.payload));
    if let Some(target) = primary {
        match unlock_from_bytes(&target.payload, DocKind::Config, passphrase) {
            Ok((_, key)) => return Ok(key),
            Err(CryptoError::AuthFailed | CryptoError::InvalidHeader) => {
                if let Some(b) = targets
                    .iter()
                    .find(|t| t.path == bak && is_encrypted_bytes(&t.payload))
                {
                    if let Ok((_, key)) = unlock_from_bytes(&b.payload, DocKind::Config, passphrase)
                    {
                        return Ok(key);
                    }
                }
                return Err(CryptoError::AuthFailed.into());
            }
            Err(err) => return Err(err.into()),
        }
    }
    if let Some(b) = targets
        .iter()
        .find(|t| t.path == bak && is_encrypted_bytes(&t.payload))
    {
        let (_, key) = unlock_from_bytes(&b.payload, DocKind::Config, passphrase)?;
        return Ok(key);
    }
    Err(CryptoError::NotEncrypted.into())
}

#[cfg(test)]
mod tests {
    use super::{AppConfig, Argon2Params, CryptoError, PersistenceStore};
    use std::fs;
    use tempfile::tempdir;

    fn fast_params() -> Argon2Params {
        Argon2Params {
            mem_kib: 1024,
            iterations: 1,
            parallelism: 1,
        }
    }

    #[test]
    fn plaintext_primary_with_encrypted_backup_still_reports_encrypted_and_unlocks_from_backup() {
        let dir = tempdir().unwrap();
        let store = PersistenceStore::new(dir.path());
        store.save_config(&AppConfig::default()).unwrap();
        store.save_config(&AppConfig::default()).unwrap();
        store
            .enable_encryption_with_params("vault-bak-pw", fast_params())
            .unwrap();

        let plain = toml::to_string_pretty(&AppConfig::default()).unwrap();
        fs::write(dir.path().join("config.toml"), plain.as_bytes()).unwrap();

        let fresh = PersistenceStore::new(dir.path());
        assert!(fresh.is_encrypted().unwrap());
        assert_eq!(
            fresh
                .unlock("wrong-pw")
                .unwrap_err()
                .downcast_ref::<CryptoError>(),
            Some(&CryptoError::AuthFailed)
        );
        fresh.unlock("vault-bak-pw").unwrap();
        assert!(fresh.session_key().is_set());
    }

    #[test]
    fn truncated_primary_without_magic_recovers_unlock_from_encrypted_backup() {
        let dir = tempdir().unwrap();
        let store = PersistenceStore::new(dir.path());
        store.save_config(&AppConfig::default()).unwrap();
        store.save_config(&AppConfig::default()).unwrap();
        store
            .enable_encryption_with_params("vault-trunc-pw", fast_params())
            .unwrap();

        for truncated in [
            b"".as_slice(),
            b"PFE".as_slice(),
            b"corrupt-prefix".as_slice(),
        ] {
            fs::write(dir.path().join("config.toml"), truncated).unwrap();
            let fresh = PersistenceStore::new(dir.path());
            assert!(fresh.is_encrypted().unwrap());
            assert_eq!(
                fresh
                    .unlock("wrong-pw")
                    .unwrap_err()
                    .downcast_ref::<CryptoError>(),
                Some(&CryptoError::AuthFailed)
            );
            fresh.unlock("vault-trunc-pw").unwrap();
            assert!(fresh.session_key().is_set());
        }
    }

    #[test]
    fn plaintext_primary_and_backup_remain_not_encrypted() {
        let dir = tempdir().unwrap();
        let store = PersistenceStore::new(dir.path());
        store.save_config(&AppConfig::default()).unwrap();
        store.save_config(&AppConfig::default()).unwrap();

        assert!(!store.is_encrypted().unwrap());
        assert_eq!(
            store
                .unlock("any-passphrase")
                .unwrap_err()
                .downcast_ref::<CryptoError>(),
            Some(&CryptoError::NotEncrypted)
        );
    }
}
