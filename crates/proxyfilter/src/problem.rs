//! Convert typed failures into safe, re-translatable notices. Never copy anyhow
//! chains, OS descriptions, names, paths, addresses or user input into notices.
/// Across the web console a problem travels as its code and the sentence the
/// server's language gives it.
impl serde::Serialize for Problem {
    fn serialize<S: serde::Serializer>(&self, target: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut fields = target.serialize_struct("Problem", 2)?;
        fields.serialize_field("code", self.code())?;
        fields.serialize_field("text", &self.text())?;
        fields.end()
    }
}

#[cfg(target_arch = "wasm32")]
impl<'de> serde::Deserialize<'de> for Problem {
    fn deserialize<D: serde::Deserializer<'de>>(source: D) -> Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        struct Sent {
            code: String,
            text: String,
        }
        let sent = <Sent as serde::Deserialize>::deserialize(source)?;
        Ok(crate::remote::problem(&sent.code, &sent.text))
    }
}

#[cfg(all(feature = "desktop", not(target_arch = "wasm32")))]
mod wire {
    use super::Problem;
    use parking_lot::Mutex;
    use std::collections::BTreeSet;
    use std::sync::OnceLock;

    const MAX_CODES: usize = 256;
    const MAX_LABELS: usize = 128;

    macro_rules! labels {
        ($($index:literal)*) => {
            [$({
                fn label() -> &'static str {
                    SENTENCES.get_or_init(Default::default).lock().get($index).copied().unwrap_or_default()
                }
                label as fn() -> &'static str
            }),*]
        };
    }

    static CODES: OnceLock<Mutex<BTreeSet<&'static str>>> = OnceLock::new();
    static SENTENCES: OnceLock<Mutex<Vec<&'static str>>> = OnceLock::new();
    const LABELS: [fn() -> &'static str; MAX_LABELS] = labels!(
        0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31
        32 33 34 35 36 37 38 39 40 41 42 43 44 45 46 47 48 49 50 51 52 53 54 55 56 57 58 59 60 61 62 63
        64 65 66 67 68 69 70 71 72 73 74 75 76 77 78 79 80 81 82 83 84 85 86 87 88 89 90 91 92 93 94 95
        96 97 98 99 100 101 102 103 104 105 106 107 108 109 110 111 112 113 114 115 116 117 118 119 120 121 122 123 124 125 126 127
    );

    fn intern_code(code: &str) -> &'static str {
        let mut set = CODES.get_or_init(Default::default).lock();
        if let Some(&known) = set.get(code) {
            return known;
        }
        if set.len() >= MAX_CODES {
            return "PF0000";
        }
        let known: &'static str = Box::leak(code.to_owned().into_boxed_str());
        set.insert(known);
        known
    }

    pub(crate) fn from_wire(code: &str, text: &str) -> Problem {
        let code = intern_code(code);
        let mut list = SENTENCES.get_or_init(Default::default).lock();
        let index = match list.iter().position(|known| *known == text) {
            Some(index) => index,
            None if list.len() < MAX_LABELS => {
                let kept: &'static str = Box::leak(text.to_owned().into_boxed_str());
                list.push(kept);
                list.len() - 1
            }
            None => {
                if list[MAX_LABELS - 1] != text {
                    let kept: &'static str = Box::leak(text.to_owned().into_boxed_str());
                    list[MAX_LABELS - 1] = kept;
                }
                MAX_LABELS - 1
            }
        };
        Problem::new(LABELS[index], code)
    }
}

#[cfg(all(feature = "desktop", not(target_arch = "wasm32")))]
impl Problem {
    /// Reconstruct a [`Problem`] received over the authenticated local UI bridge.
    pub(crate) fn from_wire(code: &str, text: &str) -> Self {
        wire::from_wire(code, text)
    }
}

#[cfg(all(feature = "desktop", not(target_arch = "wasm32")))]
impl<'de> serde::Deserialize<'de> for Problem {
    fn deserialize<D: serde::Deserializer<'de>>(source: D) -> Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        struct Sent {
            code: String,
            text: String,
        }
        let sent = <Sent as serde::Deserialize>::deserialize(source)?;
        Ok(Self::from_wire(&sent.code, &sent.text))
    }
}

#[cfg(test)]
mod tests;
mod validation;

use crate::i18n::{encryption as enc_tr, problem as tr};
use proxyfilter_core::{
    config::Corrupt,
    issue::{Issue, Position},
    CryptoError,
};
use std::{fmt, io};

/// Stored in long-lived diagnostics. The code alone is permitted in the journal.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Problem {
    label: fn() -> &'static str,
    code: &'static str,
    position: Option<Position>,
    os_error: Option<u32>,
}

impl Problem {
    pub(crate) const fn new(label: fn() -> &'static str, code: &'static str) -> Self {
        Self {
            label,
            code,
            position: None,
            os_error: None,
        }
    }

    /// Attach a bare numeric Win32 error code (never raw error text or paths).
    pub(crate) fn with_os_error(mut self, code: u32) -> Self {
        self.os_error = Some(code);
        self
    }

    /// Preserve deliberate context, such as a failed rollback rather than the
    /// error that triggered it. Unknown libraries get no string-based guesses.
    pub(crate) fn from_error(error: &anyhow::Error) -> Self {
        if let Some(problem) = error.downcast_ref::<Self>() {
            return *problem;
        }
        let mut problem = if let Some(&issue) = error.downcast_ref::<Issue>() {
            validation::describe(issue)
        } else if error.is::<Corrupt>() {
            Self::new(tr::corrupt, "PF3000")
        } else if let Some(&crypto_err) = error.downcast_ref::<CryptoError>() {
            Self::crypto(crypto_err)
        } else if let Some(io_error) = error.downcast_ref::<io::Error>() {
            Self::io(io_error.kind())
        } else {
            Self::UNKNOWN
        };
        problem.position = error.downcast_ref::<Position>().copied();
        problem
    }

    const UNKNOWN: Self = Self::new(tr::unclassified, "PF0000");

    fn crypto(err: CryptoError) -> Self {
        match err {
            CryptoError::Locked => Self::new(enc_tr::err_locked, "PF1040"),
            CryptoError::AuthFailed => Self::new(enc_tr::err_auth_failed, "PF1041"),
            CryptoError::InvalidHeader => Self::new(enc_tr::err_invalid_header, "PF1042"),
            CryptoError::AlreadyEncrypted => Self::new(enc_tr::err_already_encrypted, "PF1043"),
            CryptoError::NotEncrypted => Self::new(enc_tr::err_not_encrypted, "PF1044"),
            CryptoError::InvalidPassphrase => Self::new(enc_tr::err_invalid_passphrase, "PF1045"),
            CryptoError::PassphraseFile => Self::new(enc_tr::err_passphrase_file, "PF1046"),
            CryptoError::MigrationFailed => Self::new(enc_tr::err_migration_failed, "PF1047"),
            CryptoError::ServiceNeedsPassphraseFile => {
                Self::new(enc_tr::err_service_needs_passphrase_file, "PF1048")
            }
        }
    }

    fn io(kind: io::ErrorKind) -> Self {
        use io::ErrorKind;
        match kind {
            ErrorKind::PermissionDenied => Self::new(tr::permission, "PF0001"),
            ErrorKind::AddrInUse => Self::new(tr::in_use, "PF0002"),
            ErrorKind::AddrNotAvailable => Self::new(tr::unavailable, "PF0003"),
            ErrorKind::NotFound => Self::new(tr::not_found, "PF0004"),
            ErrorKind::StorageFull => Self::new(tr::space, "PF0005"),
            ErrorKind::ReadOnlyFilesystem => Self::new(tr::read_only, "PF0006"),
            ErrorKind::TimedOut => Self::new(tr::timeout, "PF0007"),
            ErrorKind::Unsupported => Self::new(tr::unsupported, "PF0008"),
            _ => Self::UNKNOWN,
        }
    }

    pub(crate) fn or(self, fallback: Self) -> Self {
        if self.code == Self::UNKNOWN.code {
            fallback
        } else {
            self
        }
    }

    pub(crate) fn code(self) -> &'static str {
        self.code
    }

    /// Fields need the reason without a synthetic index from single-item validation.
    pub(crate) fn text(self) -> &'static str {
        (self.label)()
    }

    /// Render this problem in a specific built-in locale without altering the
    /// active display language (used for bilingual startup failure recovery).
    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn display_in(self, locale: crate::i18n::Locale) -> String {
        crate::i18n::with_locale(locale, || self.to_string())
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reason = self.text();
        match self.position {
            Some(Position::Node(n)) => f.write_str(&tr::node(n, reason))?,
            Some(Position::Group(n)) => f.write_str(&tr::group(n, reason))?,
            Some(Position::Rule(n)) => f.write_str(&tr::rule(n, reason))?,
            Some(Position::Default) => f.write_str(&tr::default_action(reason))?,
            Some(Position::Chain(n)) => f.write_str(&tr::chain(n, reason))?,
            None => f.write_str(reason)?,
        }
        if let Some(code) = self.os_error {
            write!(f, " (Win32 {code})")?;
        }
        Ok(())
    }
}

impl std::error::Error for Problem {}
