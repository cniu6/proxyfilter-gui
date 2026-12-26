//! Guard the two application directories and opened files before doing I/O.
//! The runtime holds the application data-directory lock for this lifetime.

use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, ErrorKind};
use std::path::Path;

fn plain(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
    }
    !meta.is_symlink()
}

fn directory(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() || !plain(&meta) {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(())
}

pub(super) fn ensure_dir(root: &Path) -> io::Result<()> {
    directory(root.parent().ok_or(ErrorKind::InvalidInput)?)?;
    match directory(root) {
        Err(e) if e.kind() == ErrorKind::NotFound => {
            #[cfg(unix)]
            let builder = {
                use std::os::unix::fs::DirBuilderExt;
                let mut builder = fs::DirBuilder::new();
                builder.mode(0o700);
                builder
            };
            #[cfg(not(unix))]
            let builder = fs::DirBuilder::new();
            match builder.create(root) {
                Err(e) if e.kind() != ErrorKind::AlreadyExists => Err(e),
                _ => directory(root),
            }
        }
        result => result,
    }
}

#[cfg(windows)]
fn single_link(file: &File, _: &Metadata) -> io::Result<bool> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileStandardInfo, GetFileInformationByHandleEx, FILE_STANDARD_INFO,
    };
    let mut info = FILE_STANDARD_INFO::default();
    // SAFETY: the File owns a live handle for the duration of this synchronous
    // call. The writable output matches the requested class and exact byte size.
    let success = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileStandardInfo,
            std::ptr::from_mut(&mut info).cast(),
            size_of::<FILE_STANDARD_INFO>() as u32,
        )
    };
    if success == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(info.NumberOfLinks == 1 && !info.DeletePending)
}

#[cfg(unix)]
fn single_link(file: &File, path_meta: &Metadata) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let opened = file.metadata()?;
    Ok(opened.nlink() == 1 && opened.dev() == path_meta.dev() && opened.ino() == path_meta.ino())
}

/// Regular files only. Never truncate a name supplied by the filesystem.
pub(super) fn checked_file(path: &Path, append: bool, create: bool) -> io::Result<File> {
    ensure_dir(path.parent().ok_or(ErrorKind::InvalidInput)?)?;
    let check = || {
        let meta = fs::symlink_metadata(path)?;
        if !meta.is_file() || !plain(&meta) {
            return Err(io::Error::from(ErrorKind::InvalidData));
        }
        Ok(meta)
    };
    if !create {
        check()?;
    }
    let mut options = OpenOptions::new();
    options.read(true).append(append).create_new(create);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        options
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(FILE_SHARE_READ);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    if create {
        if let Some(folder) = path.parent() {
            proxyfilter_core::config::give_to_folder_owner(&file, folder);
        }
    }
    let meta = file.metadata()?;
    if !meta.is_file() || !plain(&meta) || !single_link(&file, &check()?)? {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(file)
}
