//! A verified package is kept in the data directory, so that asking for the
//! same release again, also after a restart, does not download it twice.

use super::{Asset, Download};
use std::{fs, io, path::Path, path::PathBuf};

fn folder(data_dir: &Path) -> PathBuf {
    data_dir.join("updates")
}

/// Keep a copy of a package that passed verification. Only the newest stays.
pub(super) fn keep(data_dir: &Path, download: &Download) -> io::Result<()> {
    let folder = folder(data_dir);
    fs::create_dir_all(&folder)?;
    clear(data_dir);
    // Never a half-written file under the final name. The temporary one gets a
    // fresh name, so nothing planted in the folder is written through.
    let mut part = tempfile::NamedTempFile::new_in(&folder)?;
    io::copy(&mut fs::File::open(download.path())?, part.as_file_mut())?;
    part.as_file().sync_all()?;
    part.persist(folder.join(&download.asset.name))
        .map_err(|err| err.error)?;
    Ok(())
}

/// A staged copy of the kept package, when its size and SHA-256 are still what
/// GitHub publishes for `asset`. One that no longer matches is removed.
pub(super) fn reuse(data_dir: &Path, asset: &Asset) -> Option<Download> {
    let kept = folder(data_dir).join(&asset.name);
    let found = fs::symlink_metadata(&kept).ok()?;
    if !found.is_file() {
        return None;
    }
    // Not worth copying when even the size is wrong.
    if found.len() != asset.size {
        let _ = fs::remove_file(&kept);
        return None;
    }
    // Installed from a private directory of its own, like a fresh download.
    let staged = Download::stage(asset.clone()).ok()?;
    fs::copy(&kept, staged.path()).ok()?;
    if staged.verify().is_err() {
        let _ = fs::remove_file(&kept);
        return None;
    }
    Some(staged)
}

/// Remove the kept package, for instance once it has been installed.
pub(super) fn clear(data_dir: &Path) {
    let Ok(entries) = fs::read_dir(folder(data_dir)) else {
        return;
    };
    for entry in entries.flatten() {
        let ours = entry
            .file_name()
            .to_str()
            .is_some_and(|name| name == "package.part" || name.starts_with("ProxyFilterGUI-"));
        if ours && entry.file_type().is_ok_and(|kind| kind.is_file()) {
            let _ = fs::remove_file(entry.path());
        }
    }
}
