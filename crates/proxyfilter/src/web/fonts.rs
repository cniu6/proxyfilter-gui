//! The font files the window draws its text with, for the page to use too.
//! Asian scripts are left to the browser, which has them already.

use std::path::{Path, PathBuf};

const WINDOWS: [&str; 6] = [
    "SegUIVar.ttf",
    "segoeui.ttf",
    "seguisb.ttf",
    "segoeuib.ttf",
    "consola.ttf",
    // Stands in where Segoe UI has been removed.
    "arial.ttf",
];
/// Linux distributions agree on these names, not on the folders.
const LINUX: [&str; 7] = [
    "NotoSans-Regular.ttf",
    "NotoSans-Medium.ttf",
    "NotoSans-SemiBold.ttf",
    "NotoSans-Bold.ttf",
    "DejaVuSans.ttf",
    "DejaVuSans-Bold.ttf",
    "DejaVuSansMono.ttf",
];
const MACOS: [&str; 2] = [
    "/System/Library/Fonts/SFNS.ttf",
    "/System/Library/Fonts/SFNSMono.ttf",
];

pub(super) fn installed() -> Vec<PathBuf> {
    if cfg!(windows) {
        let fonts =
            PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()))
                .join("Fonts");
        WINDOWS
            .map(|name| fonts.join(name))
            .into_iter()
            .filter(|file| file.is_file())
            .collect()
    } else if cfg!(target_os = "macos") {
        MACOS
            .map(PathBuf::from)
            .into_iter()
            .filter(|file| file.is_file())
            .collect()
    } else {
        named(Path::new("/usr/share/fonts"), &LINUX)
    }
}

/// The files called like one of `names` under `root`, in the order of `names`.
fn named(root: &Path, names: &[&str]) -> Vec<PathBuf> {
    let mut found: Vec<Option<PathBuf>> = vec![None; names.len()];
    let mut folders = vec![(root.to_owned(), 0)];
    while let Some((folder, depth)) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                if depth < 3 {
                    folders.push((path, depth + 1));
                }
            } else if let Some(index) = names.iter().position(|name| entry.file_name() == *name) {
                found[index].get_or_insert(path);
            }
        }
    }
    found.into_iter().flatten().collect()
}
