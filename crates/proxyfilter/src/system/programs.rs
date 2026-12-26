//! Programs found in a folder or chosen as files, running or not.
//!
//! Rules match the executable the system reports for a connection, so only
//! real executables are offered. A script is run by its interpreter and a
//! shortcut only points elsewhere; naming either in a rule would never match.
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Folder levels below the chosen one.
const MAX_DEPTH: usize = 8;
/// Directory entries examined per scan, so choosing a whole disk still ends.
const MAX_ENTRIES: usize = 60_000;
/// Programs listed per scan.
const MAX_PROGRAMS: usize = 2_000;

/// One program on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProgramFile {
    /// What rules match: the executable's file name.
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
    /// Further executables shipped inside a macOS application bundle. Its
    /// network traffic usually comes from one of these helpers.
    pub helpers: Vec<String>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Scan {
    pub programs: Vec<ProgramFile>,
    /// A limit ended the scan before the folder was finished.
    pub truncated: bool,
    /// Subfolders the current user may not read.
    pub unreadable: usize,
}

#[cfg_attr(windows, allow(dead_code))]
fn is_native_image(head: &[u8]) -> bool {
    let Some(magic) = head.first_chunk::<4>() else {
        return false;
    };
    if cfg!(target_os = "macos") {
        // Mach-O in both widths and byte orders, and universal binaries.
        matches!(
            u32::from_be_bytes(*magic),
            0xfeed_face | 0xfeed_facf | 0xcefa_edfe | 0xcffa_edfe | 0xcafe_babe | 0xcafe_babf
        )
    } else {
        magic == b"\x7fELF"
    }
}

/// Shared libraries often carry the executable bit too.
#[cfg_attr(windows, allow(dead_code))]
fn is_library(name: &str) -> bool {
    name.ends_with(".so") || name.contains(".so.") || name.ends_with(".dylib")
}

#[cfg(windows)]
fn is_program(path: &Path, meta: &fs::Metadata) -> bool {
    meta.is_file()
        && path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
}

#[cfg(not(windows))]
fn is_program(path: &Path, meta: &fs::Metadata) -> bool {
    use std::io::Read;
    use std::os::unix::fs::PermissionsExt;
    if !meta.is_file()
        || meta.permissions().mode() & 0o111 == 0
        || path
            .file_name()
            .is_none_or(|name| is_library(&name.to_string_lossy()))
    {
        return false;
    }
    let mut head = [0u8; 4];
    fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut head))
        .is_ok()
        && is_native_image(&head)
}

fn is_bundle(path: &Path) -> bool {
    cfg!(target_os = "macos")
        && path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
        && path.join("Contents/MacOS").is_dir()
}

fn file_name(path: &Path) -> Option<String> {
    Some(path.file_name()?.to_str()?.to_owned())
}

/// One executable file. Links are followed: the system reports the target.
fn program(path: &Path) -> Option<ProgramFile> {
    let real = fs::canonicalize(path).ok()?;
    let real = plain(real);
    let meta = fs::metadata(&real).ok()?;
    is_program(&real, &meta).then_some(())?;
    Some(ProgramFile {
        name: file_name(&real)?,
        size: meta.len(),
        path: real,
        helpers: Vec::new(),
    })
}

/// Drop the `\\?\` prefix `canonicalize` adds on Windows, where a normal
/// path means the same.
fn plain(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|text| text.strip_prefix(r"\\?\")) {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path,
    }
}

/// A macOS bundle as one program: its main executable plus every helper.
fn bundle(path: &Path) -> Option<ProgramFile> {
    let main_folder = path.join("Contents/MacOS");
    let mut mains: Vec<ProgramFile> = fs::read_dir(&main_folder)
        .ok()?
        .filter_map(|entry| program(&entry.ok()?.path()))
        .collect();
    // The main executable is normally named after the bundle.
    let stem = path.file_stem()?.to_string_lossy().to_lowercase();
    mains.sort_by_key(|p| (p.name.to_lowercase() != stem, p.name.to_lowercase()));
    let main = mains.first()?.clone();
    let mut helpers = Vec::new();
    let mut seen = HashSet::from([main.name.to_lowercase()]);
    let mut budget = MAX_ENTRIES / 4;
    let mut stack = vec![(path.join("Contents"), 0)];
    while let Some((folder, depth)) = stack.pop() {
        let Ok(entries) = fs::read_dir(folder) else {
            continue;
        };
        for entry in entries.flatten() {
            if budget == 0 {
                break;
            }
            budget -= 1;
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() && depth < 12 {
                stack.push((entry.path(), depth + 1));
            } else if kind.is_file() {
                if let Some(found) = program(&entry.path()) {
                    if seen.insert(found.name.to_lowercase()) {
                        helpers.push(found.name);
                    }
                }
            }
        }
    }
    helpers.sort_by_key(|name| name.to_lowercase());
    Some(ProgramFile {
        path: path.to_owned(),
        helpers,
        ..main
    })
}

/// The program a chosen file or bundle stands for, or `None` when it is not
/// one a rule could match.
pub(crate) fn inspect(path: &Path) -> Option<ProgramFile> {
    if is_bundle(path) {
        bundle(path)
    } else {
        program(path)
    }
}

/// Entries of each kind shown when looking through one folder.
const MAX_LISTED: usize = 1_000;

/// One folder, for the page's own chooser: a browser's file dialog shows the
/// computer the browser is on, not the one the rules are for.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Listing {
    /// Empty for the list of Windows drives.
    pub path: PathBuf,
    pub parent: Option<PathBuf>,
    pub folders: Vec<PathBuf>,
    /// Programs only.
    pub files: Vec<PathBuf>,
    pub truncated: bool,
}

/// What `folder` holds. `None` starts in the home folder; an empty path asks
/// for the top: the drives on Windows, `/` elsewhere.
pub(crate) fn list(folder: Option<&Path>) -> io::Result<Listing> {
    let folder = match folder {
        Some(folder) if !folder.as_os_str().is_empty() => folder.to_owned(),
        Some(_) if cfg!(windows) => return Ok(drives()),
        Some(_) => PathBuf::from("/"),
        None => std::env::home_dir().unwrap_or_else(|| PathBuf::from("/")),
    };
    let mut out = Listing {
        parent: folder
            .parent()
            .map(Path::to_owned)
            .or_else(|| cfg!(windows).then(PathBuf::new)),
        path: folder,
        ..Listing::default()
    };
    for entry in fs::read_dir(&out.path)?.flatten() {
        let path = entry.path();
        // Follows links, so that a linked program or folder is offered.
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if meta.is_dir() && !is_bundle(&path) {
            out.folders.push(path);
        } else if is_bundle(&path) || is_program(&path, &meta) {
            out.files.push(path);
        }
    }
    for found in [&mut out.folders, &mut out.files] {
        found.sort_by_cached_key(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().to_lowercase())
        });
        out.truncated |= found.len() > MAX_LISTED;
        found.truncate(MAX_LISTED);
    }
    Ok(out)
}

fn drives() -> Listing {
    Listing {
        folders: (b'C'..=b'Z')
            .map(|letter| PathBuf::from(format!("{}:\\", letter as char)))
            .filter(|root| root.is_dir())
            .collect(),
        ..Listing::default()
    }
}

/// Every program in `folder` and below, sorted by name. Linked folders are
/// not entered, so a link cycle cannot trap the scan.
pub(crate) fn scan(folder: &Path, cancel: &AtomicBool) -> io::Result<Scan> {
    let mut out = Scan::default();
    let mut seen = HashSet::new();
    let mut budget = MAX_ENTRIES;
    let mut stack = vec![(folder.to_owned(), 0usize)];
    while let Some((folder, depth)) = stack.pop() {
        let entries = match fs::read_dir(&folder) {
            Ok(entries) => entries,
            // The chosen folder itself must be readable.
            Err(error) if depth == 0 => return Err(error),
            Err(_) => {
                out.unreadable += 1;
                continue;
            }
        };
        for entry in entries.flatten() {
            if cancel.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            if budget == 0 || out.programs.len() >= MAX_PROGRAMS {
                out.truncated = true;
                stack.clear();
                break;
            }
            budget -= 1;
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let found = if is_bundle(&path) {
                bundle(&path)
            } else if kind.is_dir() {
                if depth < MAX_DEPTH {
                    stack.push((path, depth + 1));
                } else {
                    out.truncated = true;
                }
                None
            } else {
                program(&path)
            };
            // Several links may lead to one executable.
            if let Some(found) = found.filter(|p| seen.insert(p.path.clone())) {
                out.programs.push(found);
            }
        }
    }
    out.programs
        .sort_by_cached_key(|p| (p.name.to_lowercase(), p.path.clone()));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real executable of this system, small enough to copy around.
    fn sample() -> PathBuf {
        #[cfg(windows)]
        return PathBuf::from(r"C:\Windows\System32\where.exe");
        #[cfg(not(windows))]
        PathBuf::from("/bin/sleep")
    }

    fn exe(name: &str) -> String {
        if cfg!(windows) {
            format!("{name}.exe")
        } else {
            name.to_owned()
        }
    }

    fn put(folder: &Path, name: &str) -> PathBuf {
        fs::create_dir_all(folder).unwrap();
        let path = folder.join(name);
        fs::copy(sample(), &path).unwrap();
        path
    }

    fn names(scan: &Scan) -> Vec<&str> {
        scan.programs.iter().map(|p| p.name.as_str()).collect()
    }

    #[test]
    fn a_folder_lists_nested_programs_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), &exe("Zeta"));
        put(&dir.path().join("bin/deep"), &exe("alpha"));
        fs::write(dir.path().join("readme.txt"), "text").unwrap();
        fs::write(dir.path().join(exe("empty") + ".cfg"), "").unwrap();
        let scan = scan(dir.path(), &AtomicBool::new(false)).unwrap();
        assert_eq!(names(&scan), [exe("alpha"), exe("Zeta")]);
        assert!(!scan.truncated);
        assert!(scan.programs.iter().all(|p| p.size > 0));
    }

    #[cfg(unix)]
    #[test]
    fn scripts_and_libraries_are_not_programs_and_links_name_their_target() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("start.sh");
        fs::write(&script, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        put(dir.path(), "libfoo.so.1");
        let real = put(&dir.path().join("lib"), "firefox-bin");
        symlink(&real, dir.path().join("firefox")).unwrap();
        // A folder that contains itself must not loop.
        symlink(dir.path(), dir.path().join("again")).unwrap();
        assert!(inspect(&script).is_none());
        assert_eq!(
            inspect(&dir.path().join("firefox")).unwrap().name,
            "firefox-bin"
        );
        let scan = scan(dir.path(), &AtomicBool::new(false)).unwrap();
        assert_eq!(names(&scan), ["firefox-bin"]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_bundle_is_one_program_with_its_helpers() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("Demo.app");
        put(&app.join("Contents/MacOS"), "Demo");
        put(
            &app.join("Contents/Frameworks/Demo Helper.app/Contents/MacOS"),
            "Demo Helper",
        );
        let scan = scan(dir.path(), &AtomicBool::new(false)).unwrap();
        assert_eq!(names(&scan), ["Demo"]);
        assert_eq!(scan.programs[0].helpers, ["Demo Helper"]);
        assert_eq!(inspect(&app).unwrap().helpers.len(), 1);
    }

    #[test]
    fn a_missing_folder_is_an_error_and_a_cancelled_scan_stops() {
        let dir = tempfile::tempdir().unwrap();
        assert!(scan(&dir.path().join("gone"), &AtomicBool::new(false)).is_err());
        put(dir.path(), &exe("one"));
        let stopped = scan(dir.path(), &AtomicBool::new(true)).unwrap_err();
        assert_eq!(stopped.kind(), io::ErrorKind::Interrupted);
    }

    #[test]
    fn verbatim_drive_paths_are_shown_plainly() {
        assert_eq!(
            plain(PathBuf::from(r"\\?\C:\Apps\a.exe")),
            PathBuf::from(r"C:\Apps\a.exe")
        );
        let share = PathBuf::from(r"\\?\UNC\server\a.exe");
        assert_eq!(plain(share.clone()), share);
    }

    #[test]
    fn one_folder_lists_its_folders_and_programs_only() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("zeta")).unwrap();
        std::fs::create_dir(dir.path().join("Alpha")).unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"text").unwrap();
        let found = list(Some(dir.path())).unwrap();
        assert_eq!(
            found.folders,
            [dir.path().join("Alpha"), dir.path().join("zeta")]
        );
        assert!(found.files.is_empty() && !found.truncated);
        assert_eq!(found.parent.as_deref(), dir.path().parent());
        assert!(list(Some(&dir.path().join("missing"))).is_err());
    }
}
