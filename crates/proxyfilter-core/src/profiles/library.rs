//! Directory-backed storage for [`RoutingProfile`] snapshots.
//!
//! All public methods serialize on a process-wide mutex so concurrent UI
//! workers cannot interleave a read-modify-write on the same file.

use super::{
    valid_profile_id, valid_profile_name, ProfileInfo, RoutingProfile, MAX_PROFILES,
    MAX_PROFILE_NAME_CHARS, PROFILE_VERSION,
};
use crate::config::{
    atomic_write, decrypt_bytes, encrypt_bytes, is_encrypted_bytes, CryptoError, DocKind,
    SessionKeyHandle, MAX_ENCRYPTED_BYTES, MAX_PROFILE_BYTES,
};
use anyhow::{anyhow, ensure, Context, Result};
use parking_lot::{Mutex, MutexGuard};
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

/// Serializes access to the profile directory for this process.
static ACCESS: Mutex<()> = Mutex::new(());

pub(crate) fn library_access_lock() -> MutexGuard<'static, ()> {
    ACCESS.lock()
}

/// Directory-backed store for routing snapshots under `<data_dir>/profiles`.
pub struct ProfileLibrary {
    dir: PathBuf,
    session_key: SessionKeyHandle,
}

impl ProfileLibrary {
    /// Store profiles under `<data_dir>/profiles`.
    pub fn new(data_dir: impl AsRef<Path>) -> Self {
        Self::with_session_key(data_dir, SessionKeyHandle::new())
    }

    /// Store profiles sharing the active in-memory session key with `PersistenceStore`.
    pub fn with_session_key(data_dir: impl AsRef<Path>, session_key: SessionKeyHandle) -> Self {
        Self {
            dir: data_dir.as_ref().join("profiles"),
            session_key,
        }
    }

    fn decode_stored_with_key(
        bytes: &[u8],
        key: Option<&crate::config::SessionKey>,
    ) -> Result<RoutingProfile> {
        if is_encrypted_bytes(bytes) {
            let key = key.ok_or(CryptoError::Locked)?;
            let plain = decrypt_bytes(bytes, DocKind::Profile, key)?;
            decode_profile(&plain)
        } else {
            ensure!(bytes.len() <= MAX_PROFILE_BYTES, "档案文件超过 8 MiB");
            decode_profile(bytes)
        }
    }

    fn decode_stored(&self, bytes: &[u8]) -> Result<RoutingProfile> {
        self.session_key
            .with_key(|key| Self::decode_stored_with_key(bytes, key))
    }

    fn encode_with_key(
        profile: &RoutingProfile,
        key: Option<&crate::config::SessionKey>,
    ) -> Result<Zeroizing<Vec<u8>>> {
        let text = Zeroizing::new(encode_profile(profile)?);
        match key {
            Some(key) => Ok(Zeroizing::new(encrypt_bytes(
                text.as_bytes(),
                DocKind::Profile,
                key,
            )?)),
            None => Ok(Zeroizing::new(text.as_bytes().to_vec())),
        }
    }

    fn encode_for_storage(&self, profile: &RoutingProfile) -> Result<Zeroizing<Vec<u8>>> {
        self.session_key
            .with_key(|key| Self::encode_with_key(profile, key))
    }

    fn path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.toml"))
    }

    fn bak_path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.toml.bak"))
    }

    /// Every `.toml` plain file in the directory as `(id, path)` pairs.
    /// Invalid stems are kept so `list` can report them; callers that need a
    /// loadable profile must still check `valid_profile_id`.
    fn toms(&self) -> Result<Vec<(String, PathBuf)>> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut out = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|ext| ext != "toml") {
                continue;
            }
            let Ok(meta) = path.symlink_metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            out.push((stem.to_string(), path));
        }
        Ok(out)
    }

    /// Display names of every decodable profile, for uniqueness checks.
    fn names(&self) -> Result<Vec<(String, String)>> {
        let mut out = Vec::new();
        for (id, path) in self.toms()? {
            if let Ok(Some(bytes)) = read_file(&path) {
                if let Ok(profile) = self.decode_stored(&bytes) {
                    out.push((id, profile.name));
                }
            }
        }
        Ok(out)
    }

    /// Whether any decodable profile already uses `name` (case-insensitive).
    pub fn name_in_use(&self, name: &str) -> Result<bool> {
        let _guard = ACCESS.lock();
        Ok(self
            .names()?
            .iter()
            .any(|(_, existing)| existing.eq_ignore_ascii_case(name.trim())))
    }

    /// Read and decode one profile. The ID must satisfy `valid_profile_id`;
    /// this is the only public load path.
    pub fn load(&self, id: &str) -> Result<RoutingProfile> {
        ensure!(valid_profile_id(id), "档案 ID 无效");
        let _guard = ACCESS.lock();
        self.load_inner(id)
    }

    fn load_inner(&self, id: &str) -> Result<RoutingProfile> {
        let bytes = read_file(&self.path(id))?.ok_or_else(|| anyhow!("档案不存在"))?;
        self.decode_stored(&bytes)
    }

    /// List every profile file, sorted by display name then ID. Corrupt,
    /// foreign-version and oversized files appear with `error` set so the UI
    /// can still offer deletion.
    pub fn list(&self) -> Result<Vec<ProfileInfo>> {
        let _guard = ACCESS.lock();
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut infos = Vec::new();
        let mut scanned = 0usize;
        let mut overflow = false;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|ext| ext != "toml") {
                continue;
            }
            let Ok(meta) = path.symlink_metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            scanned += 1;
            if scanned > MAX_PROFILES * 2 {
                overflow = true;
                break;
            }
            let id = path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default();
            if !valid_profile_id(&id) {
                infos.push(ProfileInfo {
                    id,
                    name: String::new(),
                    summary: None,
                    error: Some("档案 ID 无效".to_string()),
                });
                continue;
            }
            match read_file(&path)
                .and_then(|bytes| bytes.map(|raw| self.decode_stored(&raw)).transpose())
            {
                Ok(Some(profile)) => infos.push(ProfileInfo {
                    id,
                    name: profile.name.clone(),
                    summary: Some(profile.summary()),
                    error: None,
                }),
                Ok(None) => {}
                Err(error) => infos.push(ProfileInfo {
                    id,
                    name: String::new(),
                    summary: None,
                    error: Some(format!("{error:#}")),
                }),
            }
        }
        if overflow {
            infos.push(ProfileInfo {
                id: String::new(),
                name: String::new(),
                summary: None,
                error: Some(format!("档案数量超出显示上限 {}", MAX_PROFILES * 2)),
            });
        }
        infos.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(infos)
    }

    /// Persist a snapshot atomically, rotating the previous *valid* file into
    /// the single-generation `.bak` first. The file must already exist; use
    /// `sync` to (re)create the active profile's file.
    pub fn save(&self, id: &str, profile: &RoutingProfile) -> Result<()> {
        ensure!(valid_profile_id(id), "档案 ID 无效");
        let _guard = ACCESS.lock();
        for (other, name) in self.names()? {
            if other != id && name.eq_ignore_ascii_case(profile.name.trim()) {
                return Err(anyhow!("档案名称已存在"));
            }
        }
        let mut owned = profile.clone();
        owned.name = owned.name.trim().to_string();
        owned.validate()?;
        ensure!(self.path(id).try_exists()?, "档案不存在");
        self.store(id, &owned, true)
    }

    /// Write-through used after every successful config commit: overwrite the
    /// active profile's file with the committed routing, keeping the stored
    /// display name. Creates the file when missing (e.g. deleted while active)
    /// and never rotates `.bak` — sync is the live mirror, not a revision.
    pub fn sync(&self, id: &str, routing: &RoutingProfile) -> Result<()> {
        ensure!(valid_profile_id(id), "档案 ID 无效");
        let _guard = ACCESS.lock();
        let name = match read_file(&self.path(id)) {
            Ok(Some(bytes)) => self
                .decode_stored(&bytes)
                .map(|profile| profile.name)
                .unwrap_or_else(|_| id.to_string()),
            _ => id.to_string(),
        };
        let mut owned = routing.clone();
        owned.name = name;
        owned.validate()?;
        self.store(id, &owned, false)
    }

    /// Store a validated snapshot, optionally backing up the previous file.
    /// Caller must hold `ACCESS`.
    fn store(&self, id: &str, profile: &RoutingProfile, backup: bool) -> Result<()> {
        let old = read_file(&self.path(id))?;
        let existing_bak = read_file(&self.bak_path(id))?;
        // Hold one session-key read lock across validation and encoding so a
        // concurrent shutdown/clear cannot downgrade an encrypted write to plaintext.
        let (to_backup, encoded) = self.session_key.with_key(|key| -> Result<_> {
            let mut to_backup = None;
            let bak_encrypted = existing_bak.as_deref().is_some_and(is_encrypted_bytes);
            if let Some(ref old) = old {
                if is_encrypted_bytes(old) {
                    let key = key.ok_or(CryptoError::Locked)?;
                    // Refuse to overwrite an encrypted profile that fails authentication
                    // or comes from a future profile schema version (single decrypt).
                    let plain = decrypt_bytes(old, DocKind::Profile, key)?;
                    if is_future_profile_version(&plain) {
                        return Err(anyhow!("文件来自更新版本，无法降级或覆盖"));
                    }
                    decode_profile(&plain)?;
                    if backup {
                        to_backup = Some(old.as_slice());
                    }
                } else {
                    if is_future_profile_version(old) {
                        return Err(anyhow!("文件来自更新版本，无法降级或覆盖"));
                    }
                    // Never write plaintext or mix keys alongside an encrypted backup,
                    // whether rotating `.bak` in `save` or mirroring live routing in `sync`.
                    if bak_encrypted {
                        return Err(if key.is_none() {
                            CryptoError::Locked.into()
                        } else {
                            CryptoError::AuthFailed.into()
                        });
                    }
                    if backup && Self::decode_stored_with_key(old, key).is_ok() {
                        to_backup = Some(old.as_slice());
                    }
                }
            } else if let Some(ref bak) = existing_bak {
                // When recreating a missing primary (e.g. `sync`), still honor an
                // encrypted or future-version `.bak` so sync cannot downgrade or mix keys.
                if bak_encrypted {
                    let key = key.ok_or(CryptoError::Locked)?;
                    let plain = decrypt_bytes(bak, DocKind::Profile, key)?;
                    if is_future_profile_version(&plain) {
                        return Err(anyhow!("文件来自更新版本，无法降级或覆盖"));
                    }
                } else if is_future_profile_version(bak) {
                    return Err(anyhow!("文件来自更新版本，无法降级或覆盖"));
                }
            }
            let encoded = Self::encode_with_key(profile, key)?;
            Ok((to_backup, encoded))
        })?;
        if let Some(prev) = to_backup {
            atomic_write(&self.bak_path(id), prev).context("保存档案备份失败")?;
        }
        atomic_write(&self.path(id), &encoded).context("保存档案失败")
    }

    /// Create a new profile from `profile`, assigning a fresh ID. `name` is
    /// trimmed and must be unique across decodable profiles.
    pub fn create(&self, name: &str, profile: &RoutingProfile) -> Result<String> {
        let name = name.trim();
        ensure!(
            valid_profile_name(name),
            "档案名称需为 1 至 {MAX_PROFILE_NAME_CHARS} 个字符且不含控制字符"
        );
        let _guard = ACCESS.lock();
        ensure!(
            !self
                .names()?
                .iter()
                .any(|(_, existing)| existing.eq_ignore_ascii_case(name)),
            "档案名称已存在"
        );
        ensure!(self.toms()?.len() < MAX_PROFILES, "档案数量已达上限");
        let mut owned = profile.clone();
        owned.name = name.to_string();
        owned.validate()?;
        let id = self.fresh_id()?;
        let encoded = self.encode_for_storage(&owned)?;
        atomic_write(&self.path(&id), &encoded).context("保存档案失败")?;
        Ok(id)
    }

    /// Rename a profile's display name; the ID and routing stay untouched.
    pub fn rename(&self, id: &str, name: &str) -> Result<()> {
        ensure!(valid_profile_id(id), "档案 ID 无效");
        let name = name.trim();
        ensure!(
            valid_profile_name(name),
            "档案名称需为 1 至 {MAX_PROFILE_NAME_CHARS} 个字符且不含控制字符"
        );
        let _guard = ACCESS.lock();
        for (other, existing) in self.names()? {
            if other != id && existing.eq_ignore_ascii_case(name) {
                return Err(anyhow!("档案名称已存在"));
            }
        }
        let mut owned = self.load_inner(id)?;
        owned.name = name.to_string();
        owned.validate()?;
        self.store(id, &owned, true)
    }

    /// Remove both the profile and its single-generation backup. Missing files
    /// are not an error so deletion is idempotent. Unlike `load`, this accepts
    /// any separator-free stem so files listed with an `error` (invalid IDs,
    /// foreign names) remain removable; real stems can never contain `/` or
    /// `\`, and the explicit check keeps traversal impossible by construction.
    pub fn delete(&self, id: &str) -> Result<()> {
        ensure!(
            !id.is_empty()
                && id != "."
                && id != ".."
                && id.len() <= 255
                && !id.contains(['/', '\\', ':'])
                && !id.chars().any(char::is_control),
            "档案 ID 无效"
        );
        let _guard = ACCESS.lock();
        for suffix in ["toml", "toml.bak"] {
            match fs::remove_file(self.dir.join(format!("{id}.{suffix}"))) {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }

    /// Collision-free ID drawn from the clock; retries advance the counter to
    /// cover same-tick creates, and `try_exists` keeps it honest across restarts.
    fn fresh_id(&self) -> Result<String> {
        let base = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default();
        for offset in 0..64u128 {
            let candidate = format!("p-{:032x}", base.wrapping_add(offset));
            if !self.path(&candidate).try_exists()? {
                return Ok(candidate);
            }
        }
        Err(anyhow!("无法生成不重复的档案 ID"))
    }

    /// Read raw file bytes of a stored profile without re-encoding.
    /// Returns `Ok(None)` only when the file does not exist.
    pub fn read_raw_bytes(&self, id: &str) -> Result<Option<Vec<u8>>> {
        ensure!(valid_profile_id(id), "档案 ID 无效");
        let _guard = ACCESS.lock();
        read_file(&self.path(id))
    }

    /// Restore a profile file after a failed live commit without rotating the
    /// uncommitted draft into `.bak`. Passing `None` removes the newly created file.
    pub fn restore_raw_bytes(&self, id: &str, bytes: Option<&[u8]>) -> Result<()> {
        ensure!(valid_profile_id(id), "档案 ID 无效");
        let _guard = ACCESS.lock();
        match bytes {
            Some(prev) => atomic_write(&self.path(id), prev).context("恢复档案原文件失败"),
            None => match fs::remove_file(self.path(id)) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error).context("清理未生效档案文件失败"),
            },
        }
    }

    /// Read canonical TOML text of a stored profile (for the in-app TOML editor).
    pub fn read_raw_toml(&self, id: &str) -> Result<String> {
        ensure!(valid_profile_id(id), "档案 ID 无效");
        let _guard = ACCESS.lock();
        let bytes = read_file(&self.path(id))?.ok_or_else(|| anyhow!("档案不存在"))?;
        let profile = self.decode_stored(&bytes)?;
        encode_profile(&profile)
    }

    /// Validate raw TOML text and overwrite an existing profile (keeping `.bak` safety).
    pub fn save_raw_toml(&self, id: &str, raw: &str) -> Result<RoutingProfile> {
        let mut parsed = decode_profile_toml(raw)?;
        parsed.profile_version = PROFILE_VERSION;
        self.save(id, &parsed)?;
        Ok(parsed)
    }

    /// Decode a canonical TOML profile and store it as a new saved profile entry.
    pub fn create_from_toml(&self, raw: &str) -> Result<(String, RoutingProfile)> {
        let mut parsed = decode_profile_toml(raw)?;
        parsed.profile_version = PROFILE_VERSION;
        let name = parsed.name.trim().to_string();
        let id = self.create(&name, &parsed)?;
        Ok((id, parsed))
    }
}

/// Public entry point to decode canonical TOML profile text cleanly.
pub fn decode_profile_toml(raw: &str) -> Result<RoutingProfile> {
    ensure!(raw.len() <= MAX_PROFILE_BYTES, "档案文件超过 8 MiB");
    decode_profile(raw.as_bytes())
}

/// Public entry point to serialize a validated profile into extensible canonical TOML.
pub fn encode_profile_toml(profile: &RoutingProfile) -> Result<String> {
    let mut normalized = profile.clone();
    normalized.profile_version = PROFILE_VERSION;
    encode_profile(&normalized)
}

/// If `raw` has a TOML syntax error, return its 1-based `(line, column)` without leaking content.
pub fn toml_error_location(raw: &str) -> Option<(usize, usize)> {
    let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let err = toml::from_str::<toml::Table>(text).err()?;
    let offset = err.span().map(|s| s.start).unwrap_or(0).min(text.len());
    let prefix = &text[..offset];
    let line = prefix.bytes().filter(|&b| b == b'\n').count() + 1;
    let col = prefix
        .rsplit('\n')
        .next()
        .map(|s| s.chars().count() + 1)
        .unwrap_or(1);
    Some((line, col))
}

#[cfg(unix)]
const fn unix_open_flags() -> i32 {
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    {
        // O_NOFOLLOW | O_NONBLOCK
        0x0100 | 0x0004
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        #[cfg(any(
            target_arch = "arm",
            target_arch = "aarch64",
            target_arch = "powerpc",
            target_arch = "powerpc64",
            target_arch = "m68k"
        ))]
        const O_NOFOLLOW: i32 = 0x8000;
        #[cfg(not(any(
            target_arch = "arm",
            target_arch = "aarch64",
            target_arch = "powerpc",
            target_arch = "powerpc64",
            target_arch = "m68k"
        )))]
        const O_NOFOLLOW: i32 = 0x0002_0000;

        #[cfg(any(target_arch = "mips", target_arch = "mips64"))]
        const O_NONBLOCK: i32 = 0x0080;
        #[cfg(any(target_arch = "sparc", target_arch = "sparc64"))]
        const O_NONBLOCK: i32 = 0x4000;
        #[cfg(not(any(
            target_arch = "mips",
            target_arch = "mips64",
            target_arch = "sparc",
            target_arch = "sparc64"
        )))]
        const O_NONBLOCK: i32 = 0x0800;

        O_NOFOLLOW | O_NONBLOCK
    }
    #[cfg(not(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly",
        target_os = "linux",
        target_os = "android"
    )))]
    {
        0
    }
}

/// Read a profile file, rejecting symlinks, FIFOs, directories and oversized
/// content via the opened handle before any decoding happens.
fn read_file(path: &Path) -> Result<Option<Vec<u8>>> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Refuse symlinks atomically and prevent blocking on FIFOs.
        options.custom_flags(unix_open_flags());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Open reparse points directly so symlink verification runs on the opened handle.
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let meta = file.metadata()?;
    ensure!(meta.is_file(), "档案路径不是普通文件");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
        ensure!(
            meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "档案路径不是普通文件"
        );
    }
    let mut bytes = Vec::new();
    file.take(MAX_ENCRYPTED_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if is_encrypted_bytes(&bytes) {
        ensure!(bytes.len() <= MAX_ENCRYPTED_BYTES, "档案文件超过 8 MiB");
    } else {
        ensure!(bytes.len() <= MAX_PROFILE_BYTES, "档案文件超过 8 MiB");
    }
    Ok(Some(bytes))
}

/// Decode a profile TOML document. Unknown fields anywhere in the tree and
/// versions newer than `PROFILE_VERSION` are rejected, matching config rules.
fn decode_profile(bytes: &[u8]) -> Result<RoutingProfile> {
    let text = std::str::from_utf8(bytes).map_err(|_| anyhow!("档案文件已损坏或格式错误"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let root: toml::Table =
        toml::from_str(text).map_err(|_| anyhow!("档案文件已损坏或格式错误"))?;
    ensure!(!root.is_empty(), "档案文件已损坏或格式错误");
    if let Some(version) = root.get("profile_version").and_then(|v| v.as_integer()) {
        ensure!(
            version <= i64::from(PROFILE_VERSION),
            "文件来自更新版本，无法降级或覆盖"
        );
    }
    drop(root);
    let mut unknown = false;
    let profile: RoutingProfile =
        serde_ignored::deserialize(toml::Deserializer::new(text), |path| {
            let _ = path;
            unknown = true;
        })
        .map_err(|_| anyhow!("档案字段类型、名称或必填项有误"))?;
    ensure!(!unknown, "档案含未支持字段，已拒绝读取");
    profile.validate()?;
    Ok(profile)
}

fn is_future_profile_version(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Ok(root) = toml::from_str::<toml::Table>(text) else {
        return false;
    };
    root.get("profile_version")
        .and_then(|v| v.as_integer())
        .is_some_and(|version| version > i64::from(PROFILE_VERSION))
}

fn encode_profile(profile: &RoutingProfile) -> Result<String> {
    let mut normalized = profile.clone();
    normalized.profile_version = PROFILE_VERSION;
    normalized.validate()?;
    let text = toml::to_string_pretty(&normalized).map_err(|_| anyhow!("档案无法保存为 TOML"))?;
    ensure!(text.len() <= MAX_PROFILE_BYTES, "档案文件超过 8 MiB");
    Ok(text)
}
