//! Versioned passphrase-protected envelope for `config.toml` and routing profiles.
//!
//! Format (v1):
//! - `0..6`: magic `b"PFENC\0"`
//! - `6`: format version (`1`)
//! - `7`: KDF ID (`1` = Argon2id v0x13)
//! - `8`: AEAD ID (`1` = XChaCha20-Poly1305)
//! - `9`: document kind (`1` = config, `2` = profile; shared by `.bak` copies)
//! - `10`: master salt length in bytes (`16..=64`, default `32`)
//! - `11`: per-write file salt length in bytes (`16..=64`, default `32`)
//! - `12`: nonce length in bytes (`24`)
//! - `13`: flags (`0`)
//! - `14..18`: Argon2id memory in KiB (`u32` LE)
//! - `18..22`: Argon2id iterations (`u32` LE)
//! - `22..26`: Argon2id parallelism (`u32` LE)
//! - `26..28`: reserved (`0u16` LE)
//! - `master_salt` (`master_salt_len` bytes)
//! - `file_salt` (`file_salt_len` bytes, fresh random per write)
//! - `nonce` (`24` bytes, fresh random per write)
//! - XChaCha20-Poly1305 ciphertext + 16-byte tag, with the entire header as AAD.
//!
//! Only the Argon2id-derived master key lives in memory (wrapped in `Zeroizing`);
//! raw passphrases are never retained.

use super::MAX_PROFILE_BYTES;
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    Key, XChaCha20Poly1305, XNonce,
};
use hkdf::Hkdf;
use parking_lot::RwLock;
use sha2::Sha256;
use std::fmt;
use std::sync::Arc;
use thiserror::Error;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

/// Magic prefix distinguishing encrypted envelopes from plaintext TOML documents.
pub const ENVELOPE_MAGIC: &[u8; 6] = b"PFENC\0";

const FORMAT_VERSION: u8 = 1;
const KDF_ARGON2ID: u8 = 1;
const AEAD_XCHACHA20_POLY1305: u8 = 1;
const FIXED_HEADER_LEN: usize = 28;
const DEFAULT_SALT_LEN: usize = 32;
const MIN_SALT_LEN: usize = 16;
const MAX_SALT_LEN: usize = 64;
const NONCE_LEN: usize = 24;
const TAG_LEN: usize = 16;
const HKDF_INFO_PREFIX: &[u8] = b"proxyfilter-enc-v1\0";

/// Maximum accepted passphrase length in UTF-8 bytes.
pub const MAX_PASSPHRASE_BYTES: usize = 1024;

/// Upper bound on an encrypted envelope file (8 MiB payload + max header + tag).
pub const MAX_ENCRYPTED_BYTES: usize =
    MAX_PROFILE_BYTES + FIXED_HEADER_LEN + MAX_SALT_LEN + MAX_SALT_LEN + NONCE_LEN + TAG_LEN;

/// Upper bounds preventing malformed headers from exhausting memory or CPU.
const MAX_ARGON2_MEM_KIB: u32 = 262_144; // 256 MiB
const MAX_ARGON2_ITERATIONS: u32 = 16;
const MAX_ARGON2_PARALLELISM: u32 = 8;
const MAX_ARGON2_COST: u64 = 1_048_576; // mem_kib * iterations ceiling (~5x DEFAULT)

/// Document domain bound into the header and AEAD associated data.
///
/// Backups keep the same kind as their primary file because backup rotation
/// preserves the previous encrypted bytes verbatim.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum DocKind {
    Config = 1,
    Profile = 2,
    /// Kept lookups that can be rebuilt; no backup or migration covers them.
    Cache = 3,
}

impl DocKind {
    fn from_byte(value: u8) -> Option<Self> {
        match value {
            1 => Some(Self::Config),
            2 => Some(Self::Profile),
            3 => Some(Self::Cache),
            _ => None,
        }
    }
}

/// Argon2id parameters stored inside each file header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Argon2Params {
    pub mem_kib: u32,
    pub iterations: u32,
    pub parallelism: u32,
}

impl Argon2Params {
    /// Production default (~64 MiB RAM, 3 iterations, 1 lane).
    pub const DEFAULT: Self = Self {
        mem_kib: 65_536,
        iterations: 3,
        parallelism: 1,
    };

    /// Validate against Argon2id invariants and anti-DoS resource ceilings.
    pub fn validate(self) -> Result<(), CryptoError> {
        if !(1..=MAX_ARGON2_PARALLELISM).contains(&self.parallelism) {
            return Err(CryptoError::InvalidHeader);
        }
        if !(1..=MAX_ARGON2_ITERATIONS).contains(&self.iterations) {
            return Err(CryptoError::InvalidHeader);
        }
        let min_mem = self.parallelism.saturating_mul(8);
        if self.mem_kib < min_mem || self.mem_kib > MAX_ARGON2_MEM_KIB {
            return Err(CryptoError::InvalidHeader);
        }
        let cost = u64::from(self.mem_kib).saturating_mul(u64::from(self.iterations));
        if cost > MAX_ARGON2_COST {
            return Err(CryptoError::InvalidHeader);
        }
        Ok(())
    }
}

impl Default for Argon2Params {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Typed, secret-free errors surfaced across core, CLI, and desktop UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum CryptoError {
    #[error("configuration is encrypted; passphrase required to unlock")]
    Locked,
    #[error("wrong passphrase or encrypted data was tampered with")]
    AuthFailed,
    #[error("encrypted file header is invalid, truncated, or unsupported")]
    InvalidHeader,
    #[error("configuration is already encrypted")]
    AlreadyEncrypted,
    #[error("configuration is not currently encrypted")]
    NotEncrypted,
    #[error("passphrase must be 1 to 1024 bytes")]
    InvalidPassphrase,
    #[error("cannot read passphrase file")]
    PassphraseFile,
    #[error("encryption migration failed; original files and backups were kept intact")]
    MigrationFailed,
    #[error("service mode requires PROXYFILTER_PASSPHRASE_FILE when configuration is encrypted")]
    ServiceNeedsPassphraseFile,
}

/// In-memory session key derived from the user's passphrase via Argon2id.
/// Zeroized automatically on drop; never logs or formats key bytes.
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct SessionKey {
    master_key: Zeroizing<[u8; 32]>,
    master_salt: Vec<u8>,
    #[zeroize(skip)]
    params: Argon2Params,
}

impl fmt::Debug for SessionKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SessionKey([REDACTED])")
    }
}

impl SessionKey {
    /// Generate a fresh random master salt and derive a session key from `passphrase`.
    pub fn generate(passphrase: &str, params: Argon2Params) -> Result<Self, CryptoError> {
        validate_passphrase(passphrase)?;
        params.validate()?;
        let mut salt = vec![0u8; DEFAULT_SALT_LEN];
        getrandom::getrandom(&mut salt).map_err(|_| CryptoError::MigrationFailed)?;
        let master_key = derive_master_key(passphrase, &salt, params)?;
        Ok(Self {
            master_key,
            master_salt: salt,
            params,
        })
    }

    /// Derive a session key matching an existing header's salt and Argon2id parameters.
    fn derive_for(
        passphrase: &str,
        salt: &[u8],
        params: Argon2Params,
    ) -> Result<Self, CryptoError> {
        validate_passphrase(passphrase)?;
        params.validate()?;
        if !(MIN_SALT_LEN..=MAX_SALT_LEN).contains(&salt.len()) {
            return Err(CryptoError::InvalidHeader);
        }
        let master_key = derive_master_key(passphrase, salt, params)?;
        Ok(Self {
            master_key,
            master_salt: salt.to_vec(),
            params,
        })
    }

    /// Return the Argon2id parameters bound to this session key.
    pub fn params(&self) -> Argon2Params {
        self.params
    }
}

/// Shared holder keeping one active [`SessionKey`] synchronized between
/// `PersistenceStore` and `ProfileLibrary`.
#[derive(Clone, Default)]
pub struct SessionKeyHandle(Arc<RwLock<Option<SessionKey>>>);

impl fmt::Debug for SessionKeyHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionKeyHandle")
            .field("unlocked", &self.is_set())
            .finish()
    }
}

impl SessionKeyHandle {
    pub fn new() -> Self {
        Self::default()
    }

    /// Install a new active session key, zeroizing any previous key.
    pub fn set(&self, key: SessionKey) {
        let mut slot = self.0.write();
        *slot = Some(key);
    }

    /// Clear and zeroize the active session key.
    pub fn clear(&self) {
        let mut slot = self.0.write();
        if let Some(mut old) = slot.take() {
            old.zeroize();
        }
    }

    /// Whether a session key is currently held in memory.
    pub fn is_set(&self) -> bool {
        self.0.read().is_some()
    }

    /// Borrow the active session key for one operation.
    pub fn with_key<R>(&self, f: impl FnOnce(Option<&SessionKey>) -> R) -> R {
        let guard = self.0.read();
        f(guard.as_ref())
    }
}

/// Check whether `bytes` start with the ProxyFilter encrypted envelope magic.
#[inline]
pub fn is_encrypted_bytes(bytes: &[u8]) -> bool {
    bytes.starts_with(ENVELOPE_MAGIC)
}

/// Validate a non-empty UTF-8 passphrase within the allowed byte ceiling.
pub fn validate_passphrase(passphrase: &str) -> Result<(), CryptoError> {
    if passphrase.is_empty() || passphrase.len() > MAX_PASSPHRASE_BYTES {
        return Err(CryptoError::InvalidPassphrase);
    }
    Ok(())
}

struct ParsedHeader<'a> {
    doc_kind: DocKind,
    params: Argon2Params,
    master_salt: &'a [u8],
    file_salt: &'a [u8],
    nonce: &'a [u8],
    header_bytes: &'a [u8],
    ciphertext: &'a [u8],
}

fn parse_header(raw: &[u8]) -> Result<ParsedHeader<'_>, CryptoError> {
    if raw.len() < FIXED_HEADER_LEN || !is_encrypted_bytes(raw) {
        return Err(CryptoError::InvalidHeader);
    }
    if raw[6] != FORMAT_VERSION || raw[7] != KDF_ARGON2ID || raw[8] != AEAD_XCHACHA20_POLY1305 {
        return Err(CryptoError::InvalidHeader);
    }
    let doc_kind = DocKind::from_byte(raw[9]).ok_or(CryptoError::InvalidHeader)?;
    let master_salt_len = usize::from(raw[10]);
    let file_salt_len = usize::from(raw[11]);
    let nonce_len = usize::from(raw[12]);
    let flags = raw[13];
    if !(MIN_SALT_LEN..=MAX_SALT_LEN).contains(&master_salt_len)
        || !(MIN_SALT_LEN..=MAX_SALT_LEN).contains(&file_salt_len)
        || nonce_len != NONCE_LEN
        || flags != 0
    {
        return Err(CryptoError::InvalidHeader);
    }
    let mem_kib = u32::from_le_bytes(raw[14..18].try_into().unwrap());
    let iterations = u32::from_le_bytes(raw[18..22].try_into().unwrap());
    let parallelism = u32::from_le_bytes(raw[22..26].try_into().unwrap());
    let reserved = u16::from_le_bytes(raw[26..28].try_into().unwrap());
    if reserved != 0 {
        return Err(CryptoError::InvalidHeader);
    }
    let params = Argon2Params {
        mem_kib,
        iterations,
        parallelism,
    };
    params.validate()?;

    let header_len = FIXED_HEADER_LEN
        .checked_add(master_salt_len)
        .and_then(|n| n.checked_add(file_salt_len))
        .and_then(|n| n.checked_add(nonce_len))
        .ok_or(CryptoError::InvalidHeader)?;
    if raw.len() < header_len + TAG_LEN || raw.len() > MAX_ENCRYPTED_BYTES {
        return Err(CryptoError::InvalidHeader);
    }
    let s0 = FIXED_HEADER_LEN;
    let s1 = s0 + master_salt_len;
    let s2 = s1 + file_salt_len;
    Ok(ParsedHeader {
        doc_kind,
        params,
        master_salt: &raw[s0..s1],
        file_salt: &raw[s1..s2],
        nonce: &raw[s2..header_len],
        header_bytes: &raw[..header_len],
        ciphertext: &raw[header_len..],
    })
}

fn derive_master_key(
    passphrase: &str,
    salt: &[u8],
    params: Argon2Params,
) -> Result<Zeroizing<[u8; 32]>, CryptoError> {
    let a2_params = Params::new(
        params.mem_kib,
        params.iterations,
        params.parallelism,
        Some(32),
    )
    .map_err(|_| CryptoError::InvalidHeader)?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, a2_params);
    let mut key = Zeroizing::new([0u8; 32]);
    argon2
        .hash_password_into(passphrase.as_bytes(), salt, &mut *key)
        .map_err(|_| CryptoError::AuthFailed)?;
    Ok(key)
}

fn derive_file_key(
    master_key: &[u8; 32],
    file_salt: &[u8],
    kind: DocKind,
) -> Result<Zeroizing<[u8; 32]>, CryptoError> {
    let (mut prk_raw, _) = Hkdf::<Sha256>::extract(Some(file_salt), master_key);
    let mut prk = Zeroizing::new([0u8; 32]);
    prk.copy_from_slice(prk_raw.as_slice());
    prk_raw.as_mut_slice().zeroize();
    let hk = Hkdf::<Sha256>::from_prk(prk.as_slice()).map_err(|_| CryptoError::AuthFailed)?;
    let mut info = Zeroizing::new([0u8; HKDF_INFO_PREFIX.len() + 1]);
    info[..HKDF_INFO_PREFIX.len()].copy_from_slice(HKDF_INFO_PREFIX);
    info[HKDF_INFO_PREFIX.len()] = kind as u8;
    let mut file_key = Zeroizing::new([0u8; 32]);
    hk.expand(info.as_slice(), file_key.as_mut_slice())
        .map_err(|_| CryptoError::AuthFailed)?;
    Ok(file_key)
}

/// Encrypt `plaintext` into a fresh self-describing envelope with a new random
/// per-write `file_salt` and 192-bit XChaCha20-Poly1305 `nonce`.
pub fn encrypt_bytes(
    plaintext: &[u8],
    kind: DocKind,
    session_key: &SessionKey,
) -> Result<Vec<u8>, CryptoError> {
    if plaintext.len() > MAX_PROFILE_BYTES {
        return Err(CryptoError::MigrationFailed);
    }
    if !(MIN_SALT_LEN..=MAX_SALT_LEN).contains(&session_key.master_salt.len()) {
        return Err(CryptoError::InvalidHeader);
    }
    let mut file_salt = [0u8; DEFAULT_SALT_LEN];
    let mut nonce = [0u8; NONCE_LEN];
    getrandom::getrandom(&mut file_salt).map_err(|_| CryptoError::MigrationFailed)?;
    getrandom::getrandom(&mut nonce).map_err(|_| CryptoError::MigrationFailed)?;

    let header_len =
        FIXED_HEADER_LEN + session_key.master_salt.len() + file_salt.len() + nonce.len();
    let mut header = Vec::with_capacity(header_len);
    header.extend_from_slice(ENVELOPE_MAGIC);
    header.push(FORMAT_VERSION);
    header.push(KDF_ARGON2ID);
    header.push(AEAD_XCHACHA20_POLY1305);
    header.push(kind as u8);
    header.push(session_key.master_salt.len() as u8);
    header.push(file_salt.len() as u8);
    header.push(nonce.len() as u8);
    header.push(0); // flags
    header.extend_from_slice(&session_key.params.mem_kib.to_le_bytes());
    header.extend_from_slice(&session_key.params.iterations.to_le_bytes());
    header.extend_from_slice(&session_key.params.parallelism.to_le_bytes());
    header.extend_from_slice(&0u16.to_le_bytes()); // reserved
    header.extend_from_slice(&session_key.master_salt);
    header.extend_from_slice(&file_salt);
    header.extend_from_slice(&nonce);

    let file_key = derive_file_key(&session_key.master_key, &file_salt, kind)?;
    let cipher = XChaCha20Poly1305::new(Key::from_slice(&*file_key));
    let ciphertext = cipher
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: plaintext,
                aad: &header,
            },
        )
        .map_err(|_| CryptoError::MigrationFailed)?;

    let mut out = Vec::with_capacity(header.len() + ciphertext.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// Authenticate and decrypt an encrypted envelope using an unlocked [`SessionKey`].
pub fn decrypt_bytes(
    raw: &[u8],
    expected_kind: DocKind,
    session_key: &SessionKey,
) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    let parsed = parse_header(raw)?;
    if parsed.doc_kind != expected_kind {
        return Err(CryptoError::AuthFailed);
    }
    if parsed.params != session_key.params
        || parsed.master_salt != session_key.master_salt.as_slice()
    {
        return Err(CryptoError::AuthFailed);
    }
    let file_key = derive_file_key(&session_key.master_key, parsed.file_salt, expected_kind)?;
    let cipher = XChaCha20Poly1305::new(Key::from_slice(&*file_key));
    let plaintext = cipher
        .decrypt(
            XNonce::from_slice(parsed.nonce),
            Payload {
                msg: parsed.ciphertext,
                aad: parsed.header_bytes,
            },
        )
        .map_err(|_| CryptoError::AuthFailed)?;
    Ok(Zeroizing::new(plaintext))
}

/// Derive a [`SessionKey`] from `raw`'s header + `passphrase`, verify AEAD
/// authentication, and return `(plaintext, session_key)`.
pub fn unlock_from_bytes(
    raw: &[u8],
    expected_kind: DocKind,
    passphrase: &str,
) -> Result<(Zeroizing<Vec<u8>>, SessionKey), CryptoError> {
    let parsed = parse_header(raw)?;
    if parsed.doc_kind != expected_kind {
        return Err(CryptoError::AuthFailed);
    }
    let session_key = SessionKey::derive_for(passphrase, parsed.master_salt, parsed.params)?;
    let file_key = derive_file_key(&session_key.master_key, parsed.file_salt, expected_kind)?;
    let cipher = XChaCha20Poly1305::new(Key::from_slice(&*file_key));
    let plaintext = cipher
        .decrypt(
            XNonce::from_slice(parsed.nonce),
            Payload {
                msg: parsed.ciphertext,
                aad: parsed.header_bytes,
            },
        )
        .map_err(|_| CryptoError::AuthFailed)?;
    Ok((Zeroizing::new(plaintext), session_key))
}

/// Read the Argon2id parameters stored in an envelope header without decrypting.
#[cfg(test)]
pub(crate) fn inspect_params(raw: &[u8]) -> Result<Argon2Params, CryptoError> {
    Ok(parse_header(raw)?.params)
}

#[cfg(test)]
mod tests {
    use super::{derive_file_key, DocKind, Hkdf, Sha256, HKDF_INFO_PREFIX};

    #[test]
    fn derive_file_key_matches_rfc5869_and_separates_domains() {
        let master = [0x42u8; 32];
        let salt = [0x17u8; 32];
        let mut keys = Vec::new();
        for kind in [DocKind::Config, DocKind::Profile, DocKind::Cache] {
            let derived = derive_file_key(&master, &salt, kind).unwrap();
            let hk = Hkdf::<Sha256>::new(Some(&salt), &master);
            let mut info = Vec::from(HKDF_INFO_PREFIX);
            info.push(kind as u8);
            let mut expected = [0u8; 32];
            hk.expand(&info, &mut expected).unwrap();
            assert_eq!(*derived, expected);
            keys.push(*derived);
        }
        assert_ne!(keys[0], keys[1]);
        assert_ne!(keys[1], keys[2]);
        assert_ne!(keys[0], keys[2]);
    }
}
