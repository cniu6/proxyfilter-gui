//! A verified package is kept in the data directory, so that asking for the
//! same release again, also after a restart, does not download it twice.

use super::{Asset, Download};
use std::io::Read;
use std::{fs, io, path::Path, path::PathBuf};

fn folder(data_dir: &Path) -> PathBuf {
    data_dir.join("updates")
}

/// Keep a copy of a package that passed verification. Only the newest stays.
pub(super) fn keep(data_dir: &Path, download: &Download) -> io::Result<()> {
    let folder = folder(data_dir);
    fs::create_dir_all(&folder)?;
    clear(data_dir);
    // Write to a unique temporary file and persist atomically so a symlink or
    // concurrent writer can never collide with a fixed `package.part` path.
    let mut source = fs::File::open(download.path())?;
    let mut temp = tempfile::NamedTempFile::new_in(&folder)?;
    io::copy(&mut source, temp.as_file_mut())?;
    temp.as_file().sync_all()?;
    temp.persist(folder.join(&download.asset.name))
        .map_err(|err| err.error)?;
    Ok(())
}

/// A staged copy of the kept package, when its size and SHA-256 are still what
/// GitHub publishes for `asset`. One that no longer matches is removed.
pub(super) fn reuse(data_dir: &Path, asset: &Asset) -> Option<Download> {
    let kept = folder(data_dir).join(&asset.name);
    let meta = fs::symlink_metadata(&kept).ok()?;
    if !meta.is_file() {
        return None;
    }
    if meta.len() != asset.size {
        let _ = fs::remove_file(&kept);
        return None;
    }
    // Installed from a private directory of its own, like a fresh download.
    let staged = Download::stage(asset.clone()).ok()?;
    let mut source = fs::File::open(&kept).ok()?;
    let mut dest = fs::File::create(staged.path()).ok()?;
    let limit = asset.size.saturating_add(1);
    let copied = io::copy(&mut (&mut source).take(limit), &mut dest).ok()?;
    drop(dest);
    if copied != asset.size || staged.verify().is_err() {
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
