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
}

/// Inject a simulated failure immediately before persisting staged file `index`
/// during the current thread's next encryption migration.
#[cfg(test)]
pub(crate) fn fail_next_migration_at(index: Option<usize>) {
    FAIL_AT_COMMIT_INDEX.with(|slot| slot.set(index));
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
    original: Zeroizing<Vec<u8>>,
}

struct StagedFile {
    path: PathBuf,
    temp: NamedTempFile,
    original: Zeroizing<Vec<u8>>,
}

fn collect_targets(config_path: &Path) -> Result<Vec<TargetFile>> {
    let mut targets = Vec::new();
    for path in [config_path.to_path_buf(), backup_path(config_path)] {
        if let Some(bytes) = read(&path, MAX_ENCRYPTED_BYTES)? {
            targets.push(TargetFile {
                path,
                kind: DocKind::Config,
                original: Zeroizing::new(bytes),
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
            targets.push(TargetFile {
                path,
                kind: DocKind::Profile,
                original: Zeroizing::new(bytes),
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
    fs::create_dir_all(dir)?;
    ensure!(!path.is_symlink(), "不允许写入符号链接");
    let mut temp = NamedTempFile::new_in(dir)?;
    temp.write_all(new_bytes)?;
    temp.as_file().sync_all()?;
    Ok(temp)
}

/// Persist staged temp files; if any persist fails, restore every file that was
/// already replaced back to its exact original bytes.
fn commit_staged(staged: Vec<StagedFile>) -> Result<()> {
    let mut replaced: Vec<(PathBuf, Zeroizing<Vec<u8>>)> = Vec::new();
    for (idx, item) in staged.into_iter().enumerate() {
        let StagedFile {
            path,
            temp,
            original,
        } = item;
        if let Err(err) = check_injected_failure(idx).and_then(|()| {
            temp.persist(&path).map_err(|e| anyhow!(e.error))?;
            Ok(())
        }) {
            for (prev_path, prev_bytes) in replaced.into_iter().rev() {
                let _ = atomic_write(&prev_path, &prev_bytes);
            }
            return Err(err.context(CryptoError::MigrationFailed));
        }
        replaced.push((path, original));
    }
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
    /// Returns `true` if `config.toml` (or, when absent, `config.toml.bak`) is an
    /// encrypted envelope. Never modifies disk state.
    pub fn is_encrypted(&self) -> Result<bool> {
        let _guard = ACCESS.lock();
        self.is_encrypted_locked()
    }

    pub(super) fn is_encrypted_locked(&self) -> Result<bool> {
        if let Some(bytes) = read(&self.config_path, MAX_ENCRYPTED_BYTES)? {
            return Ok(is_encrypted_bytes(&bytes));
        }
        if let Some(bytes) = read(&backup_path(&self.config_path), MAX_ENCRYPTED_BYTES)? {
            return Ok(is_encrypted_bytes(&bytes));
        }
        Ok(false)
    }

    /// Derive and install the in-memory session key by verifying decryption of
    /// `config.toml` (or `config.toml.bak` when primary is missing).
    /// Fails with [`CryptoError::AuthFailed`] on wrong passphrase without touching disk.
    pub fn unlock(&self, passphrase: &str) -> Result<()> {
        validate_passphrase(passphrase)?;
        let _guard = ACCESS.lock();
        let primary = read(&self.config_path, MAX_ENCRYPTED_BYTES)?;
        if let Some(ref bytes) = primary {
            if is_encrypted_bytes(bytes) {
                match unlock_from_bytes(bytes, DocKind::Config, passphrase) {
                    Ok((_, key)) => {
                        self.session_key.set(key);
                        return Ok(());
                    }
                    Err(CryptoError::AuthFailed) => {
                        // Also try an encrypted backup with the same passphrase in case
                        // primary was corrupted on disk; a wrong passphrase fails both.
                        if let Some(bak) =
                            read(&backup_path(&self.config_path), MAX_ENCRYPTED_BYTES)?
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
            return Err(CryptoError::NotEncrypted.into());
        }
        if let Some(bak) = read(&backup_path(&self.config_path), MAX_ENCRYPTED_BYTES)? {
            if is_encrypted_bytes(&bak) {
                let (_, key) = unlock_from_bytes(&bak, DocKind::Config, passphrase)?;
                self.session_key.set(key);
                return Ok(());
            }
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
        if self.is_encrypted_locked()? {
            return Err(CryptoError::AlreadyEncrypted.into());
        }
        let mut targets = collect_targets(&self.config_path)?;
        if targets.iter().any(|t| is_encrypted_bytes(&t.original)) {
            return Err(CryptoError::AlreadyEncrypted.into());
        }
        // Validate primary config if present so corrupt plaintext is not sealed over.
        if let Some(primary) = targets.iter().find(|t| t.path == self.config_path) {
            let text =
                std::str::from_utf8(&primary.original).map_err(|_| CryptoError::MigrationFailed)?;
            decode_toml(text)?;
        } else if targets.iter().all(|t| t.kind != DocKind::Config) {
            let default_text = toml::to_string_pretty(&AppConfig::default())
                .map_err(|_| anyhow!("配置无法保存为 TOML"))?;
            targets.insert(
                0,
                TargetFile {
                    path: self.config_path.clone(),
                    kind: DocKind::Config,
                    original: Zeroizing::new(default_text.into_bytes()),
                },
            );
        }
        for target in &targets {
            if target.original.len() > MAX_PROFILE_BYTES {
                return Err(CryptoError::MigrationFailed.into());
            }
        }

        let new_key = SessionKey::generate(passphrase, params)?;
        let mut staged = Vec::with_capacity(targets.len());
        for target in targets {
            let ciphertext = encrypt_and_verify(&target.original, target.kind, &new_key)?;
            let temp =
                stage_file(&target.path, &ciphertext).context(CryptoError::MigrationFailed)?;
            staged.push(StagedFile {
                path: target.path,
                temp,
                original: target.original,
            });
        }
        commit_staged(staged)?;
        self.session_key.set(new_key);
        Ok(())
    }

    /// Confirm `current_passphrase`, decrypt every encrypted file in memory, and
    /// atomically migrate `config.toml`, backups, and profiles back to plaintext.
    pub fn disable_encryption(&self, current_passphrase: &str) -> Result<()> {
        validate_passphrase(current_passphrase)?;
        let _cfg_guard = ACCESS.lock();
        let _prof_guard = library_access_lock();
        if !self.is_encrypted_locked()? {
            return Err(CryptoError::NotEncrypted.into());
        }
        let targets = collect_targets(&self.config_path)?;
        let verified_key =
            verify_passphrase_against_targets(&targets, &self.config_path, current_passphrase)?;
        let mut staged = Vec::with_capacity(targets.len());
        for target in targets {
            if !is_encrypted_bytes(&target.original) {
                continue;
            }
            let plaintext = decrypt_bytes(&target.original, target.kind, &verified_key)?;
            let temp =
                stage_file(&target.path, &plaintext).context(CryptoError::MigrationFailed)?;
            staged.push(StagedFile {
                path: target.path,
                temp,
                original: target.original,
            });
        }
        commit_staged(staged)?;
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
        if !self.is_encrypted_locked()? {
            return Err(CryptoError::NotEncrypted.into());
        }
        let targets = collect_targets(&self.config_path)?;
        let old_key =
            verify_passphrase_against_targets(&targets, &self.config_path, current_passphrase)?;

        // Decrypt every file before deriving the new key or staging any writes.
        let mut decrypted = Vec::with_capacity(targets.len());
        for target in targets {
            let plain = if is_encrypted_bytes(&target.original) {
                decrypt_bytes(&target.original, target.kind, &old_key)?
            } else {
                if target.original.len() > MAX_PROFILE_BYTES {
                    return Err(CryptoError::MigrationFailed.into());
                }
                Zeroizing::new(target.original.to_vec())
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
        commit_staged(staged)?;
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
        .find(|t| t.path == config_path && is_encrypted_bytes(&t.original));
    if let Some(target) = primary {
        match unlock_from_bytes(&target.original, DocKind::Config, passphrase) {
            Ok((_, key)) => return Ok(key),
            Err(CryptoError::AuthFailed) => {
                if let Some(b) = targets
                    .iter()
                    .find(|t| t.path == bak && is_encrypted_bytes(&t.original))
                {
                    if let Ok((_, key)) =
                        unlock_from_bytes(&b.original, DocKind::Config, passphrase)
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
        .find(|t| t.path == bak && is_encrypted_bytes(&t.original))
    {
        let (_, key) = unlock_from_bytes(&b.original, DocKind::Config, passphrase)?;
        return Ok(key);
    }
    Err(CryptoError::NotEncrypted.into())
}
