mod preferences;
pub use preferences::{Language, Preferences};

use super::native::{decode_ledger, decode_toml, Corrupt};
use super::{AppConfig, UsageLedger, CURRENT_SCHEMA_VERSION};
use anyhow::{anyhow, ensure, Context, Result};
use parking_lot::Mutex;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

pub(crate) const MAX_PROFILE_BYTES: usize = 8 * 1024 * 1024;
const MAX_LEDGER_BYTES: usize = 32 * 1024 * 1024;

/// Serialize read/rotate/replace across handles in this single-process application.
static ACCESS: Mutex<()> = Mutex::new(());

/// Low-frequency profile and usage persistence under one application data directory.
pub struct PersistenceStore {
    config_path: PathBuf,
    ledger_path: PathBuf,
}

fn read(path: &Path, max: usize) -> Result<Option<Vec<u8>>> {
    match path.symlink_metadata() {
        Ok(meta) => ensure!(meta.is_file(), "数据路径不是普通文件"),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let mut value = Vec::new();
    File::open(path)?
        .take(max as u64 + 1)
        .read_to_end(&mut value)?;
    ensure!(value.len() <= max, "文件过大，拒绝读写");
    Ok(Some(value))
}

/// No predictable staging path and no delete-before-rename window. On Unix the
/// temporary file is owner-only; Windows inherits the destination directory ACL.
pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    ensure!(!path.is_symlink(), "不允许写入符号链接");
    let mut file = NamedTempFile::new_in(dir)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|err| err.error)?;
    Ok(())
}

fn backup_path(path: &Path) -> PathBuf {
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

    fn load(&self) -> Result<(T, Option<String>)> {
        let main = read(&self.path, self.limit)?;
        let problem = match main {
            Some(ref bytes) => match self.parse(bytes) {
                Ok(value) => return Ok((value, None)),
                Err(err) if err.is::<Corrupt>() => Some(err),
                Err(err) => return Err(err),
            },
            None => None,
        };
        if let Some(bytes) = read(&backup_path(&self.path), self.limit)? {
            return Ok((
                self.parse(&bytes).context("备份不可用")?,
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

    fn replace(&self, text: &str, rotate: bool) -> Result<()> {
        ensure!(text.len() <= self.limit, "保存内容过大");
        // Re-read before every write. Do not overwrite an unsupported future file,
        // or replace a good backup with a primary that failed to parse.
        let backup = backup_path(&self.path);
        if let Some(bytes) = read(&self.path, self.limit)? {
            match self.parse(&bytes) {
                Ok(_) if rotate => {
                    if let Some(old) = read(&backup, self.limit)? {
                        if let Err(err) = self.parse(&old) {
                            if !err.is::<Corrupt>() {
                                return Err(err);
                            }
                        }
                    }
                    atomic_write(&backup, &bytes).context("保存备份失败")?;
                }
                Ok(_) => (),
                Err(err) if err.is::<Corrupt>() => {
                    let previous = read(&backup, self.limit)?.ok_or(err)?;
                    self.parse(&previous)
                        .context("没有可用备份，已保留原文件")?;
                }
                Err(err) => return Err(err),
            }
        } else if let Some(bytes) = read(&backup, self.limit)? {
            self.parse(&bytes).context("备份不可用，已保留原文件")?;
        }
        atomic_write(&self.path, text.as_bytes())
    }
}

impl PersistenceStore {
    /// Construct a store without creating files or directories.
    pub fn new(base_dir: impl AsRef<Path>) -> Self {
        let dir = base_dir.as_ref();
        Self {
            config_path: dir.join("config.toml"),
            ledger_path: dir.join("usage_ledger.json"),
        }
    }

    fn config(&self) -> Document<AppConfig> {
        Document {
            path: self.config_path.clone(),
            limit: MAX_PROFILE_BYTES,
            decode: decode_toml,
        }
    }

    fn ledger(&self) -> Document<UsageLedger> {
        Document {
            path: self.ledger_path.clone(),
            limit: MAX_LEDGER_BYTES,
            decode: decode_ledger,
        }
    }

    /// Migrate in memory. Preserve the original bytes until a validated edit is saved.
    pub fn load_config_with_warning(&self) -> Result<(AppConfig, Option<String>)> {
        let _guard = ACCESS.lock();
        self.config().load()
    }

    /// Read validated settings. Only a missing primary and backup yield defaults.
    pub fn load_or_default(&self) -> Result<AppConfig> {
        self.load_config_with_warning().map(|(cfg, _)| cfg)
    }

    fn write_config(&self, cfg: &AppConfig, rotate: bool) -> Result<()> {
        cfg.validate()?;
        let text = toml::to_string_pretty(cfg).map_err(|_| anyhow!("配置无法保存为 TOML"))?;
        let _guard = ACCESS.lock();
        self.config().replace(&text, rotate)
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

    /// Read cumulative counters and report recovery. Old versions are preserved
    /// so telemetry can explicitly account for bytes with no route attribution.
    pub fn load_ledger_with_warning(&self) -> Result<(UsageLedger, Option<String>)> {
        let _guard = ACCESS.lock();
        self.ledger().load()
    }

    /// Load totals, returning an empty ledger only on a fresh installation.
    pub fn load_ledger(&self) -> Result<UsageLedger> {
        self.load_ledger_with_warning().map(|(ledger, _)| ledger)
    }

    /// Persist cumulative totals without overwriting an incompatible ledger.
    pub fn save_ledger(&self, ledger: &UsageLedger) -> Result<()> {
        ensure!(
            ledger.schema_version <= CURRENT_SCHEMA_VERSION,
            "账本版本不兼容"
        );
        let text =
            serde_json::to_string_pretty(ledger).map_err(|_| anyhow!("无法序列化用量账本"))?;
        let _guard = ACCESS.lock();
        self.ledger().replace(&text, true)
    }
}
