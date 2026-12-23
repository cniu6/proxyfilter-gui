//! Journal ownership requires both a canonical name and a matching private
//! format marker. Never infer ownership from the extension alone.

use super::clock::{valid_date, Stamp};
use super::platform::{checked_file, ensure_dir};
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Write};
use std::path::Path;

const MIB: u64 = 1024 * 1024;
const MAX_SCAN: usize = 2048;
const BUILD: &str = if cfg!(debug_assertions) {
    "debug"
} else {
    "release"
};

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Errors,
    Panic,
}

impl Kind {
    fn tag(self) -> &'static str {
        match self {
            Self::Errors => "error",
            Self::Panic => "panic",
        }
    }

    // A fatal event must not have to wait for the ordinary writer's lock.
    // Split the 8 MiB budget so both lanes can enforce limits independently.
    fn budget(self) -> u64 {
        match self {
            Self::Errors => 7 * MIB,
            Self::Panic => MIB,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    date: u32,
    slot: u32,
}

impl Key {
    fn name(self, kind: Kind) -> String {
        format!(
            "proxyfilter-{}-{:08}-{:08}.log",
            kind.tag(),
            self.date,
            self.slot
        )
    }

    fn parse(name: &str, kind: Kind) -> Option<Self> {
        let mut parts = name.strip_suffix(".log")?.split('-');
        if parts.next()? != "proxyfilter" || parts.next()? != kind.tag() {
            return None;
        }
        let key = Self {
            date: parts.next()?.parse().ok()?,
            slot: parts.next()?.parse().ok()?,
        };
        (valid_date(key.date) && key.name(kind) == name).then_some(key)
    }

    fn marker(self, kind: Kind) -> String {
        format!("# PFJ1 {} {:08} {:08}\n", kind.tag(), self.date, self.slot)
    }

    fn verify(self, kind: Kind, file: &mut File) -> io::Result<bool> {
        let marker = self.marker(kind);
        let mut buf = vec![0; marker.len()];
        match file.read_exact(&mut buf) {
            Ok(()) => Ok(buf == marker.as_bytes()),
            Err(e) if e.kind() == ErrorKind::UnexpectedEof => Ok(false),
            Err(e) => Err(e),
        }
    }

    fn remove(self, root: &Path, kind: Kind) -> io::Result<()> {
        let path = root.join(self.name(kind));
        if !self.verify(kind, &mut checked_file(&path, false, false)?)? {
            return Err(ErrorKind::InvalidData.into());
        }
        fs::remove_file(path)
    }
}

pub(super) struct Archive<'a> {
    root: &'a Path,
    kind: Kind,
    files: Vec<(Key, u64)>,
    next: Key,
}

impl<'a> Archive<'a> {
    pub(super) fn scan(root: &'a Path, kind: Kind, stamp: Stamp) -> io::Result<Self> {
        ensure_dir(root)?;
        let mut files = Vec::new();
        let mut next = Key {
            date: stamp.date(),
            slot: 0,
        };
        for (count, entry) in fs::read_dir(root)?.enumerate() {
            if count >= MAX_SCAN {
                // Never delete based on a partial scan of an unexpected directory.
                return Err(ErrorKind::InvalidData.into());
            }
            let entry = entry?;
            let Some(key) = entry
                .file_name()
                .to_str()
                .and_then(|name| Key::parse(name, kind))
            else {
                continue;
            };
            if key.date == next.date {
                next.slot = next.slot.max(key.slot.saturating_add(1));
            }
            let mut file = checked_file(&entry.path(), false, false)?;
            if key.verify(kind, &mut file)? {
                files.push((key, file.metadata()?.len()));
            }
        }
        files.sort_unstable_by_key(|(key, _)| *key);
        Ok(Self {
            root,
            kind,
            files,
            next,
        })
    }

    /// Delete expired or oversized owned files first, then the oldest until
    /// the next event fits. All lengths include the ownership marker.
    pub(super) fn prune(&mut self, cutoff: u32, reserve: u64) -> io::Result<()> {
        let mut bytes = reserve;
        let mut kept = Vec::with_capacity(self.files.len());
        for &(key, size) in self.files.iter().rev() {
            if key.date < cutoff || size > MIB || bytes + size > self.kind.budget() {
                key.remove(self.root, self.kind)?;
            } else {
                bytes += size;
                kept.push((key, size));
            }
        }
        kept.reverse();
        self.files = kept;
        Ok(())
    }

    pub(super) fn append(mut self, stamp: Stamp, days: u16, code: &str) -> io::Result<()> {
        let line = format!("{} {} {} {code}\n", stamp.utc(), crate::VERSION, BUILD);
        let extra = line.len() as u64;
        let current = self
            .files
            .iter()
            .rev()
            .copied()
            .find(|(key, _)| key.date == self.next.date)
            .filter(|(_, size)| *size <= MIB.saturating_sub(extra));
        let marker = self.next.marker(self.kind);
        let reserve = extra
            + if current.is_none() {
                marker.len() as u64
            } else {
                0
            };
        self.prune(stamp.cutoff(days), reserve)?;
        let current = current.filter(|(key, _)| self.files.iter().any(|(k, _)| k == key));
        let mut file = if let Some((key, size)) = current {
            let mut file = checked_file(&self.root.join(key.name(self.kind)), true, false)?;
            if file.metadata()?.len() != size || !key.verify(self.kind, &mut file)? {
                return Err(ErrorKind::InvalidData.into());
            }
            file
        } else {
            if self.next.slot > 99_999_999 || reserve > MIB {
                return Err(ErrorKind::InvalidData.into());
            }
            let mut file = checked_file(&self.root.join(self.next.name(self.kind)), true, true)?;
            file.write_all(marker.as_bytes())?;
            file
        };
        file.write_all(line.as_bytes())?;
        if matches!(self.kind, Kind::Panic) {
            // Release builds abort without unwinding: no queued writes or Drop.
            file.sync_all()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
