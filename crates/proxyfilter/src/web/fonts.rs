//! The font files the window draws its text with, for the page to use too.
//! Asian scripts are left to the browser, which has them already.

use flate2::{write::GzEncoder, Compression};
use hyper::body::Bytes;
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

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

/// In-memory font payload with precomputed gzip representation and ETag.
pub(super) struct CachedFont {
    pub(super) raw: Bytes,
    pub(super) gz: Bytes,
    pub(super) etag: String,
}

static INSTALLED: OnceLock<Vec<PathBuf>> = OnceLock::new();
static CACHED: OnceLock<Vec<OnceLock<Option<CachedFont>>>> = OnceLock::new();

pub(super) fn installed() -> &'static [PathBuf] {
    INSTALLED.get_or_init(discover)
}

/// Read, gzip-compress, and hash font `index` once on a blocking thread.
pub(super) fn load_cached(index: usize) -> Option<&'static CachedFont> {
    let paths = installed();
    let slots = CACHED.get_or_init(|| (0..paths.len()).map(|_| OnceLock::new()).collect());
    let slot = slots.get(index)?;
    slot.get_or_init(|| {
        let raw = std::fs::read(&paths[index]).ok()?;
        let mut digest = Sha256::new();
        digest.update(&raw);
        let hash = digest.finalize();
        let mut etag = String::with_capacity(18);
        etag.push('"');
        for byte in &hash[..8] {
            etag.push_str(&format!("{byte:02x}"));
        }
        etag.push('"');
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        let gz = if encoder.write_all(&raw).is_ok() {
            encoder
                .finish()
                .ok()
                .map(Bytes::from)
                .unwrap_or_else(|| Bytes::from(raw.clone()))
        } else {
            Bytes::from(raw.clone())
        };
        Some(CachedFont {
            raw: Bytes::from(raw),
            gz,
            etag,
        })
    })
    .as_ref()
}

fn discover() -> Vec<PathBuf> {
    if cfg!(windows) {
        let fonts =
            PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()))
                .join("Fonts");
        let has_ui_font =
            fonts.join("SegUIVar.ttf").is_file() || fonts.join("segoeui.ttf").is_file();
        WINDOWS
            .into_iter()
            .filter(|&name| !(name == "arial.ttf" && has_ui_font))
            .map(|name| fonts.join(name))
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
