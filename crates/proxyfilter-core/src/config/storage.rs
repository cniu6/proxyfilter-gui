mod preferences;
pub use preferences::{Language, Preferences};

use super::crypto::{
    decrypt_bytes, encrypt_bytes, is_encrypted_bytes, CryptoError, DocKind, SessionKey,
    SessionKeyHandle, MAX_ENCRYPTED_BYTES,
};
use super::native::{decode_toml, Corrupt};
use super::AppConfig;
use anyhow::{anyhow, ensure, Context, Result};
use parking_lot::Mutex;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;
use zeroize::Zeroizing;

pub const MAX_PROFILE_BYTES: usize = 8 * 1024 * 1024;

/// Serialize read/rotate/replace across handles in this single-process application.
pub(super) static ACCESS: Mutex<()> = Mutex::new(());

/// Low-frequency profile persistence under one application data directory.
pub struct PersistenceStore {
    pub(super) config_path: PathBuf,
    pub(super) session_key: SessionKeyHandle,
}

#[cfg(unix)]
fn open_no_follow_nonblock(path: &Path) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    #[cfg(target_os = "macos")]
    const FLAGS: i32 = 0x0100 | 0x0004; // O_NOFOLLOW | O_NONBLOCK
    #[cfg(all(target_os = "linux", any(target_arch = "aarch64", target_arch = "arm")))]
    // Arm numbers O_NOFOLLOW differently from x86: there 0x10000 is O_DIRECT,
    // which makes an ordinary read fail with EINVAL.
    const FLAGS: i32 = 0x8000 | 0x0800; // O_NOFOLLOW | O_NONBLOCK
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "x86", target_arch = "riscv64")
    ))]
    const FLAGS: i32 = 0x20000 | 0x0800; // O_NOFOLLOW | O_NONBLOCK
    #[cfg(not(any(
        target_os = "macos",
        all(
            target_os = "linux",
            any(
                target_arch = "x86_64",
                target_arch = "x86",
                target_arch = "aarch64",
                target_arch = "arm",
                target_arch = "riscv64"
            )
        )
    )))]
    const FLAGS: i32 = 0;
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(FLAGS)
        .open(path)
}

/// Open a regular file without following symlinks (or blocking on Unix FIFOs),
/// while allowing normal Windows cloud/dedup reparse tags to hydrate transparently.
pub(crate) fn open_regular_file(path: &Path, invalid_msg: &'static str) -> Result<Option<File>> {
    match path.symlink_metadata() {
        Ok(meta) => ensure!(
            meta.is_file() && !meta.file_type().is_symlink(),
            "{invalid_msg}"
        ),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    #[cfg(unix)]
    let open_res = open_no_follow_nonblock(path);
    #[cfg(not(unix))]
    let open_res = File::open(path);
    let file = match open_res {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    ensure!(file.metadata()?.is_file(), "{invalid_msg}");
    #[cfg(not(unix))]
    {
        let post = path.symlink_metadata()?;
        ensure!(
            post.is_file() && !post.file_type().is_symlink(),
            "{invalid_msg}"
        );
    }
    Ok(Some(file))
}

pub(super) fn read(path: &Path, max: usize) -> Result<Option<Vec<u8>>> {
    let Some(file) = open_regular_file(path, "数据路径不是普通文件")? else {
        return Ok(None);
    };
    let mut value = Vec::new();
    file.take(max as u64 + 1).read_to_end(&mut value)?;
    ensure!(value.len() <= max, "文件过大，拒绝读写");
    Ok(Some(value))
}

/// No predictable staging path and no delete-before-rename window. On Unix the
/// temporary file is owner-only; Windows inherits the destination directory ACL.
/// Give a file just created to the user who owns `folder`. The boot service
/// runs as root inside a user's data folder, and what it writes there has to
/// stay readable by that user. Does nothing unless root created the file.
/// Call it only on a handle that created the file, never on one that opened an
/// existing name.
#[cfg(unix)]
pub fn give_to_folder_owner(file: &fs::File, folder: &Path) {
    use std::os::unix::fs::{fchown, MetadataExt};
    let (Ok(made), Ok(owner)) = (file.metadata(), fs::metadata(folder)) else {
        return;
    };
    if made.uid() == 0 && owner.uid() != 0 {
        let _ = fchown(file, Some(owner.uid()), Some(owner.gid()));
    }
}

/// Windows files take their access rights from the folder.
#[cfg(not(unix))]
pub fn give_to_folder_owner(_: &fs::File, _: &Path) {}

/// Create `folder` with its parents. One that root makes inside a user's folder
/// goes to that user, who otherwise could not save anything there later.
pub fn create_folder(folder: &Path) -> std::io::Result<()> {
    match fs::create_dir(folder) {
        #[cfg(unix)]
        Ok(()) => {
            // Opened without following a link, so a name swapped in the
            // meantime cannot hand over something else.
            if let (Ok(made), Some(parent)) = (open_no_follow_nonblock(folder), folder.parent()) {
                give_to_folder_owner(&made, parent);
            }
            Ok(())
        }
        #[cfg(not(unix))]
        Ok(()) => Ok(()),
        Err(_) => fs::create_dir_all(folder),
    }
}

/// Replace `path` with `bytes` through a synced temporary file next to it, so a
/// failure leaves the old content. Refuses to write through a symbolic link.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    create_folder(dir)?;
    ensure!(!path.is_symlink(), "不允许写入符号链接");
    let mut file = NamedTempFile::new_in(dir)?;
    give_to_folder_owner(file.as_file(), dir);
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|err| err.error)?;
    Ok(())
}

pub(super) fn backup_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".bak");
    PathBuf::from(name)
}

struct Document<T> {
    path: PathBuf,
    limit: usize,
    decode: fn(&str) -> Result<T>,
}

impl<T: Default> Document<T> {
    fn parse(&self, raw: &[u8]) -> Result<T> {
        (self.decode)(std::str::from_utf8(raw).map_err(|_| Corrupt("UTF-8"))?)
    }

    fn parse_with_key(&self, raw: &[u8], key: Option<&SessionKey>) -> Result<T> {
        if is_encrypted_bytes(raw) {
            let key = key.ok_or(CryptoError::Locked)?;
            let plain = decrypt_bytes(raw, DocKind::Config, key)?;
            self.parse(&plain)
        } else {
            // Once a session key is active, refuse unencrypted primary or backup bytes
            // so a missing file, damaged magic header, or downgrade cannot fall back to plaintext.
            // Reported as damage, so that a good encrypted backup still loads.
            if key.is_some() {
                return Err(Corrupt("未加密").into());
            }
            ensure!(raw.len() <= self.limit, "文件过大，拒绝读写");
            self.parse(raw)
        }
    }

    fn load(&self, key: Option<&SessionKey>) -> Result<(T, Option<String>)> {
        let backup = backup_path(&self.path);
        let main = read(&self.path, MAX_ENCRYPTED_BYTES)?;
        let main_encrypted = main.as_deref().is_some_and(is_encrypted_bytes);
        let problem = match main {
            Some(ref bytes) => match self.parse_with_key(bytes, key) {
                Ok(value) => return Ok((value, None)),
                Err(err) if main_encrypted => {
                    // Never fall back from an encrypted primary to a missing key or
                    // a plaintext backup; only recover from a valid encrypted backup
                    // that decrypts under the exact same session key.
                    let recoverable = err.is::<Corrupt>()
                        || err
                            .downcast_ref::<CryptoError>()
                            .is_some_and(|&c| c != CryptoError::Locked);
                    if recoverable {
                        if let Some(bak_bytes) = read(&backup, MAX_ENCRYPTED_BYTES)? {
                            if is_encrypted_bytes(&bak_bytes) {
                                if let Ok(value) = self.parse_with_key(&bak_bytes, key) {
                                    return Ok((
                                        value,
                                        Some(format!(
                                            "{} 缺失或损坏，已读取上一次有效备份，原文件未改动",
                                            self.path
                                                .file_name()
                                                .unwrap_or_default()
                                                .to_string_lossy()
                                        )),
                                    ));
                                }
                            }
                        }
                    }
                    return Err(err);
                }
                Err(err) if err.is::<Corrupt>() => Some(err),
                Err(err) => return Err(err),
            },
            None => None,
        };
        if let Some(bytes) = read(&backup, MAX_ENCRYPTED_BYTES)? {
            return Ok((
                self.parse_with_key(&bytes, key).context("备份不可用")?,
                Some(format!(
                    "{} 缺失或损坏，已读取上一次有效备份，原文件未改动",
                    self.path.file_name().unwrap_or_default().to_string_lossy()
                )),
            ));
        }
        match problem {
            Some(error) => Err(error.context("文件损坏且没有可用备份")),
            None => Ok((T::default(), None)),
        }
    }

    fn replace(&self, text: &str, rotate: bool, key: Option<&SessionKey>) -> Result<()> {
        ensure!(text.len() <= self.limit, "保存内容过大");
        // Re-read before every write. Do not overwrite an unsupported future file,
        // an encrypted file while locked, or replace a good backup with a corrupt primary.
        let backup = backup_path(&self.path);
        if let Some(bytes) = read(&self.path, MAX_ENCRYPTED_BYTES)? {
            if is_encrypted_bytes(&bytes) && key.is_none() {
                return Err(CryptoError::Locked.into());
            }
            match self.parse_with_key(&bytes, key) {
                Ok(_) if rotate => {
                    if let Some(old) = read(&backup, MAX_ENCRYPTED_BYTES)? {
                        if is_encrypted_bytes(&old) && !is_encrypted_bytes(&bytes) {
                            return Err(if key.is_none() {
                                CryptoError::Locked.into()
                            } else {
                                CryptoError::AuthFailed.into()
                            });
                        }
                        if let Err(err) = self.parse_with_key(&old, key) {
                            if err.downcast_ref::<CryptoError>() == Some(&CryptoError::Locked) {
                                return Err(err);
                            }
                            if !err.is::<Corrupt>() && !err.is::<CryptoError>() {
                                return Err(err);
                            }
                        }
                    }
                    atomic_write(&backup, &bytes).context("保存备份失败")?;
                }
                Ok(_) => (),
                Err(err) if err.is::<Corrupt>() || err.is::<CryptoError>() => {
                    if err.downcast_ref::<CryptoError>() == Some(&CryptoError::Locked) {
                        return Err(err);
                    }
                    let previous = read(&backup, MAX_ENCRYPTED_BYTES)?.ok_or(err)?;
                    if is_encrypted_bytes(&bytes) && !is_encrypted_bytes(&previous) {
                        return Err(CryptoError::AuthFailed.into());
                    }
                    self.parse_with_key(&previous, key)
                        .context("没有可用备份，已保留原文件")?;
                }
                Err(err) => return Err(err),
            }
        } else if let Some(bytes) = read(&backup, MAX_ENCRYPTED_BYTES)? {
            if is_encrypted_bytes(&bytes) && key.is_none() {
                return Err(CryptoError::Locked.into());
            }
            self.parse_with_key(&bytes, key)
                .context("备份不可用，已保留原文件")?;
        }
        let payload = if let Some(key) = key {
            Zeroizing::new(encrypt_bytes(text.as_bytes(), DocKind::Config, key)?)
        } else {
            Zeroizing::new(text.as_bytes().to_vec())
        };
        atomic_write(&self.path, &payload)
    }
}

impl PersistenceStore {
    /// The folder the configuration lives in.
    pub fn data_dir(&self) -> &Path {
        self.config_path.parent().unwrap_or(Path::new("."))
    }

    /// Construct a store without creating files or directories.
    pub fn new(base_dir: impl AsRef<Path>) -> Self {
        Self {
            config_path: base_dir.as_ref().join("config.toml"),
            session_key: SessionKeyHandle::new(),
        }
    }

    /// Return the shared in-memory session key handle so `ProfileLibrary`
    /// stays synchronized across unlock, enable, disable, and key rotation.
    pub fn session_key(&self) -> SessionKeyHandle {
        self.session_key.clone()
    }

    fn config(&self) -> Document<AppConfig> {
        Document {
            path: self.config_path.clone(),
            limit: MAX_PROFILE_BYTES,
            decode: decode_toml,
        }
    }

    /// Read validated settings, preserving the original bytes until a validated edit is saved.
    pub fn load_config_with_warning(&self) -> Result<(AppConfig, Option<String>)> {
        let _guard = ACCESS.lock();
        let (mut cfg, warning) = self.session_key.with_key(|key| self.config().load(key))?;
        if warning.is_some() {
            cfg.suspend_network_additions();
        }
        Ok((cfg, warning))
    }

    /// Read validated settings. Only a missing primary and backup yield defaults.
    pub fn load_or_default(&self) -> Result<AppConfig> {
        self.load_config_with_warning().map(|(cfg, _)| cfg)
    }

    fn write_config(&self, cfg: &AppConfig, rotate: bool) -> Result<()> {
        cfg.validate()?;
        let text = Zeroizing::new(
            toml::to_string_pretty(cfg).map_err(|_| anyhow!("配置无法保存为 TOML"))?,
        );
        let _guard = ACCESS.lock();
        self.session_key
            .with_key(|key| self.config().replace(&text, rotate, key))
    }

    /// Save only valid, current profiles and retain the last readable profile.
    pub fn save_config(&self, cfg: &AppConfig) -> Result<()> {
        self.write_config(cfg, true)
    }

    /// Restore the previous live configuration after failed candidate activation.
    /// The rejected candidate must never be promoted to the recovery backup.
    pub fn rollback_config(&self, previous: &AppConfig) -> Result<()> {
        self.write_config(previous, false)
    }
}

#[cfg(all(test, unix))]
mod open_flag_tests {
    use super::open_no_follow_nonblock;
    use std::io::Read;

    /// The open flags are written per architecture; a wrong number either
    /// follows a link or breaks reading an ordinary file.
    #[test]
    fn the_open_flags_read_a_file_and_refuse_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("plain.toml");
        std::fs::write(&file, b"schema_version = 6\n").unwrap();
        let mut text = Vec::new();
        open_no_follow_nonblock(&file)
            .unwrap()
            .read_to_end(&mut text)
            .unwrap();
        assert_eq!(text, b"schema_version = 6\n");

        let link = dir.path().join("link.toml");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert!(open_no_follow_nonblock(&link).is_err());
    }

    /// Only root can hand a folder to someone else, so elsewhere this checks
    /// nothing.
    #[test]
    fn a_folder_root_makes_for_a_user_belongs_to_that_user() {
        use std::os::unix::fs::{chown, MetadataExt};
        let dir = tempfile::tempdir().unwrap();
        if chown(dir.path(), Some(1234), Some(1234)).is_err() {
            return;
        }
        let made = dir.path().join("leftovers");
        super::create_folder(&made).unwrap();
        super::create_folder(&made).unwrap();
        assert_eq!(std::fs::metadata(&made).unwrap().uid(), 1234);
    }
}
