//! Hand installed builds to the platform installer. Only portable builds replace a binary.
use super::{Download, Fault, Kind, Restart, Target};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::Command,
};

pub(super) fn target() -> Result<Target, Fault> {
    let exe = env::current_exe().map_err(|_| Fault::Storage)?;
    let installed = installed_path(&exe);
    Ok(Target {
        // The Windows 7 build is a program of its own: a portable copy of it
        // must never be replaced by the Windows 10 one.
        os: if cfg!(target_vendor = "win7") {
            "windows7"
        } else {
            env::consts::OS
        },
        arch: env::consts::ARCH,
        kind: if installed {
            Kind::Installer
        } else {
            Kind::Portable
        },
        rpm: installed && cfg!(target_os = "linux") && !installed_by_dpkg(),
        appimage: !installed && running_appimage(&exe).is_some(),
    })
}

/// The file a portable update replaces: the AppImage itself when this copy
/// runs from one, otherwise the running executable.
fn portable_file() -> Result<PathBuf, Fault> {
    let exe = env::current_exe().map_err(|_| Fault::Storage)?;
    Ok(running_appimage(&exe).unwrap_or(exe))
}

fn running_appimage(exe: &Path) -> Option<PathBuf> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    appimage_file(exe, env::var_os("APPIMAGE"), env::var_os("APPDIR"))
}

/// The AppImage runtime mounts the image at `APPDIR` and names the image file
/// in `APPIMAGE`. Both must agree with the running binary before either is
/// trusted, so a stray variable cannot redirect an update to another file.
pub(crate) fn appimage_file(
    exe: &Path,
    image: Option<std::ffi::OsString>,
    mount: Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    let image = PathBuf::from(image?);
    let mount = PathBuf::from(mount?);
    if !image.is_absolute() || !mount.is_absolute() || mount.parent().is_none() {
        return None;
    }
    if !exe.starts_with(&mount) || image.starts_with(&mount) {
        return None;
    }
    fs::symlink_metadata(&image)
        .is_ok_and(|m| m.is_file())
        .then_some(image)
}

/// The Debian package and the RPM install the same files; dpkg keeps a file
/// list for its own installs, so an installed copy without one came from the RPM.
fn installed_by_dpkg() -> bool {
    if Path::new("/var/lib/dpkg/info/proxyfiltergui.list").is_file() {
        return true;
    }
    fs::read_dir("/var/lib/dpkg/info")
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with("proxyfiltergui:") && name.ends_with(".list"))
        })
}

fn in_macos_app_bundle(exe: &Path) -> bool {
    let Some(macos) = exe.parent() else {
        return false;
    };
    let Some(contents) = macos.parent() else {
        return false;
    };
    let Some(bundle) = contents.parent() else {
        return false;
    };
    macos.file_name().and_then(|n| n.to_str()) == Some("MacOS")
        && contents.file_name().and_then(|n| n.to_str()) == Some("Contents")
        && bundle
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("app"))
}

fn has_bundled_system_extension(exe: &Path) -> bool {
    let Some(contents) = exe.parent().and_then(Path::parent) else {
        return false;
    };
    fs::read_dir(contents.join("Library").join("SystemExtensions"))
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|ext| ext == "systemextension")
        })
}

pub(super) fn is_installed_path(
    exe: &Path,
    os: &str,
    has_win_uninstaller: bool,
    has_mac_sysx: bool,
) -> bool {
    match os {
        "windows" => {
            exe.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("proxyfilter.exe"))
                && has_win_uninstaller
        }
        "macos" => {
            // The portable build is the same app bundle unpacked anywhere else;
            // copies in /Applications (ProxyFilterGUI.app, or the legacy name of the
            // signed NetworkExtension build, ProxyFilter.app) and any bundle carrying a signed
            // SystemExtension must never have Contents/MacOS/proxyfilter replaced
            // in-place by an unsigned raw binary.
            has_mac_sysx
                || exe == Path::new("/Applications/ProxyFilterGUI.app/Contents/MacOS/proxyfilter")
                || exe == Path::new("/Applications/ProxyFilter.app/Contents/MacOS/proxyfilter")
        }
        _ => exe == Path::new("/opt/proxyfiltergui/proxyfilter"),
    }
}

/// Start the setup program with the signed-in user's rights: an administrator
/// process must not run a file from a folder that user can write to.
#[cfg(windows)]
fn start_setup(
    path: &Path,
    directory: &Path,
    elevated: bool,
    restart: Option<&Restart>,
) -> Result<(), Fault> {
    use super::restart::{signed_in_user, spawn_as, Signed};
    use std::os::windows::process::CommandExt;

    let flags = restart.map_or_else(
        || format!("/WAITPID={}", std::process::id()),
        |restart| restart.installer_flags(std::process::id(), elevated),
    );
    if elevated {
        match signed_in_user() {
            Some(Signed::Limited(token)) => {
                return spawn_as(&token, path, &flags, directory).map_err(|_| Fault::Elevated);
            }
            Some(Signed::SameRights) => {}
            None => return Err(Fault::Elevated),
        }
    }
    Command::new(path)
        .raw_arg(&flags)
        .current_dir(directory)
        .spawn()
        .map(drop)
        .map_err(|_| Fault::Install)
}

/// Hand a package to the desktop's own installer.
#[cfg(not(windows))]
fn open_package(path: &Path, directory: &Path) -> Result<(), Fault> {
    let mut child = Command::new(if cfg!(target_os = "macos") {
        "/usr/bin/open"
    } else {
        "/usr/bin/xdg-open"
    })
    .arg(path)
    .current_dir(directory)
    .spawn()
    .map_err(|_| Fault::Install)?;
    // An opener may start successfully and then report no application
    // association. Preserve the running session on failure.
    let start = std::time::Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(|_| Fault::Install)? {
            return if status.success() {
                Ok(())
            } else {
                Err(Fault::Install)
            };
        }
        if start.elapsed() >= std::time::Duration::from_secs(2) {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

fn installed_path(exe: &Path) -> bool {
    is_installed_path(
        exe,
        env::consts::OS,
        exe.with_file_name("Uninstall.exe").is_file(),
        has_bundled_system_extension(exe),
    )
}

/// Elevated installs are rejected on Unix and on Windows portable builds:
/// only the Windows installer branch pins the staged file (`FILE_SHARE_READ`)
/// and steps down to the signed-in user before spawning it.
fn elevated_install_policy(elevated: bool, is_windows: bool, kind: Kind) -> Result<(), Fault> {
    if !elevated {
        return Ok(());
    }
    if !is_windows || kind == Kind::Portable {
        return Err(Fault::Elevated);
    }
    Ok(())
}

impl Download {
    /// An empty private directory for `asset`, removed with the value.
    pub(super) fn stage(asset: super::Asset) -> Result<Self, Fault> {
        let mut builder = tempfile::Builder::new();
        builder.prefix("ProxyFilterGUI-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        Ok(Self {
            dir: builder.tempdir().map_err(|_| Fault::Storage)?,
            asset,
        })
    }

    /// Re-read the staged file after the user confirms. A stale result from the
    /// download worker cannot vouch for bytes that changed during the prompt.
    pub(super) fn verify(&self) -> Result<(), Fault> {
        verify(&self.path(), &self.asset)
    }

    /// Apply the update. The caller quits the program afterwards; `restart`
    /// says how the next copy comes back, and is `None` when it must not.
    pub(super) fn install(self, restart: Option<&Restart>) -> Result<(), Fault> {
        let elevated = proxyfilter_engine::probe_host(None).is_elevated;
        // Root writing into a user's folders, or opening packages, is not done
        // here; Windows only allows elevated updates through the pinned,
        // de-elevated installer branch (never elevated portable replacement).
        elevated_install_policy(elevated, cfg!(windows), self.asset.kind)?;
        let target = target()?;
        // An AppImage asset only replaces an AppImage, and a raw binary only a raw binary.
        if target.kind != self.asset.kind
            || target.appimage != self.asset.name.ends_with(".AppImage")
        {
            return Err(Fault::Install);
        }
        match self.asset.kind {
            Kind::Portable => {
                self.verify()?;
                let exe = portable_file()?;
                self.replace(&exe)?;
                if let Some(restart) = restart {
                    restart.launch(&exe).map_err(|_| Fault::Install)?;
                }
                Ok(())
            }
            Kind::Installer => {
                let path = self.path();
                // On Windows hold a read-only handle with FILE_SHARE_READ across
                // verify() and spawn() so no writer/renamer can swap the installer.
                #[cfg(windows)]
                let _pin = {
                    use std::os::windows::fs::OpenOptionsExt;
                    use windows_sys::Win32::Storage::FileSystem::{
                        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
                    };
                    fs::OpenOptions::new()
                        .read(true)
                        .share_mode(FILE_SHARE_READ)
                        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                        .open(&path)
                        .map_err(|_| Fault::Storage)?
                };
                self.verify()?;
                #[cfg(windows)]
                start_setup(&path, self.dir.path(), elevated, restart)?;
                #[cfg(not(windows))]
                open_package(&path, self.dir.path())?;
                // The system installer can outlive this process and still need the file.
                let _ = self.dir.keep();
                Ok(())
            }
        }
    }

    pub(super) fn replace(&self, exe: &Path) -> Result<(), Fault> {
        let parent = exe.parent().ok_or(Fault::Storage)?;
        if !fs::symlink_metadata(exe).is_ok_and(|m| m.is_file()) {
            return Err(Fault::Storage);
        }
        let mut builder = tempfile::Builder::new();
        builder.prefix(".proxyfilter-backup-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let stage = builder.tempdir_in(parent).map_err(|_| Fault::Storage)?;
        let original_name = exe.file_name().ok_or(Fault::Storage)?;
        let previous = stage.path().join(original_name);
        let new = stage
            .path()
            .join(if original_name.eq_ignore_ascii_case("candidate") {
                "incoming"
            } else {
                "candidate"
            });
        let mut input = fs::File::open(self.path())
            .map_err(|_| Fault::Storage)?
            .take(self.asset.size + 1);
        let mut output = fs::File::create_new(&new).map_err(|_| Fault::Storage)?;
        io::copy(&mut input, &mut output)
            .and_then(|_| output.sync_all())
            .map_err(|_| Fault::Storage)?;
        drop(output);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(exe)
                .map_err(|_| Fault::Storage)?
                .permissions()
                .mode()
                & 0o777;
            fs::set_permissions(&new, fs::Permissions::from_mode(mode))
                .map_err(|_| Fault::Storage)?;
        }
        verify(&new, &self.asset)?;
        // Commit only after a same-volume copy was checked. Never allow the
        // temporary-directory destructor to remove the only surviving original.
        #[cfg(windows)]
        fs::rename(exe, &previous).map_err(|_| Fault::Storage)?;
        #[cfg(not(windows))]
        if fs::hard_link(exe, &previous).is_err() {
            let mut backup = fs::File::create_new(&previous).map_err(|_| Fault::Storage)?;
            let mut current = fs::File::open(exe).map_err(|_| Fault::Storage)?;
            io::copy(&mut current, &mut backup)
                .and_then(|_| backup.set_permissions(current.metadata()?.permissions()))
                .and_then(|()| backup.sync_all())
                .map_err(|_| Fault::Storage)?;
        }
        if fs::rename(&new, exe).is_err() {
            #[cfg(windows)]
            if fs::rename(&previous, exe).is_err() {
                let _ = stage.keep();
            }
            return Err(Fault::Storage);
        }
        // Keep rollback backups beside standalone portable binaries, but never
        // leave `.proxyfilter-backup-*` directories inside a macOS `.app` bundle.
        if !(cfg!(target_os = "macos") && in_macos_app_bundle(exe)) {
            let kept = stage.keep();
            remove_older_backups(parent, &kept, original_name);
        }
        Ok(())
    }
}

/// One rollback copy is enough: drop those of earlier updates. A folder is only
/// removed when all it holds is what an update of this program puts there, so a
/// folder somebody added files to stays.
fn remove_older_backups(parent: &Path, keep: &Path, program: &std::ffi::OsStr) {
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let folder = entry.path();
        if folder == keep
            || !entry
                .file_name()
                .to_string_lossy()
                .starts_with(".proxyfilter-backup-")
            || !entry.file_type().is_ok_and(|kind| kind.is_dir())
        {
            continue;
        }
        let Ok(files) = fs::read_dir(&folder).and_then(Iterator::collect::<io::Result<Vec<_>>>)
        else {
            continue;
        };
        let ours = !files.is_empty()
            && files.iter().all(|file| {
                let name = file.file_name();
                (name == program || name == "candidate" || name == "incoming")
                    && file.file_type().is_ok_and(|kind| kind.is_file())
            });
        if ours {
            for file in files {
                let _ = fs::remove_file(file.path());
            }
            let _ = fs::remove_dir(&folder);
        }
    }
}

fn verify(path: &Path, asset: &super::Asset) -> Result<(), Fault> {
    let metadata = fs::symlink_metadata(path).map_err(|_| Fault::Storage)?;
    if !metadata.is_file() || metadata.len() != asset.size {
        return Err(Fault::InvalidAsset);
    }
    let file = fs::File::open(path).map_err(|_| Fault::Storage)?;
    let mut hash = Sha256::new();
    let mut reader = file.take(asset.size + 1);
    let mut buf = [0u8; 64 * 1024];
    let mut size = 0u64;
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(Fault::Storage),
        };
        hash.update(&buf[..n]);
        size += n as u64;
    }
    if size == asset.size && super::hex(&hash.finalize()) == asset.digest {
        Ok(())
    } else {
        Err(Fault::InvalidAsset)
    }
}

#[cfg(test)]
mod tests {
    use super::{elevated_install_policy, Fault, Kind};

    #[test]
    fn elevated_windows_portable_install_is_rejected_while_installer_is_allowed() {
        assert_eq!(
            elevated_install_policy(true, true, Kind::Portable),
            Err(Fault::Elevated)
        );
        assert_eq!(elevated_install_policy(true, true, Kind::Installer), Ok(()));
        assert_eq!(
            elevated_install_policy(true, false, Kind::Portable),
            Err(Fault::Elevated)
        );
        assert_eq!(
            elevated_install_policy(true, false, Kind::Installer),
            Err(Fault::Elevated)
        );
        assert_eq!(elevated_install_policy(false, true, Kind::Portable), Ok(()));
        assert_eq!(
            elevated_install_policy(false, true, Kind::Installer),
            Ok(())
        );
        assert_eq!(
            elevated_install_policy(false, false, Kind::Portable),
            Ok(())
        );
        assert_eq!(
            elevated_install_policy(false, false, Kind::Installer),
            Ok(())
        );
    }
}
