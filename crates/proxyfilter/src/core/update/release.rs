//! Compare stable releases numerically while matching the original tag and asset names exactly.
use super::{Asset, Check, Fault, Kind, Release, Target, MAX_ASSET, REPO};
use semver::Version;
use serde::Deserialize;

#[derive(Deserialize)]
struct Metadata {
    tag_name: String,
    prerelease: bool,
    draft: bool,
    body: Option<String>,
    assets: Vec<File>,
}

#[derive(Deserialize)]
struct File {
    name: String,
    browser_download_url: String,
    size: u64,
    state: String,
    digest: Option<String>,
}

impl Target {
    pub(super) fn filename(self, version: &str) -> Option<String> {
        let arch = match self.arch {
            "x86_64" => "x64",
            "aarch64" => "arm64",
            "x86" if self.os == "windows7" => "x86",
            _ => return None,
        };
        let base = format!("ProxyFilterGUI-{version}-{}-{arch}", self.os);
        Some(match (self.os, self.kind) {
            // One Windows installer serves every system and architecture.
            ("windows" | "windows7", Kind::Installer) => {
                format!("ProxyFilterGUI-{version}-windows-setup.exe")
            }
            ("windows", Kind::Portable) => format!("{base}-portable.exe"),
            ("windows7", Kind::Portable) => format!("{base}-web-portable.exe"),
            ("linux", Kind::Installer) if self.rpm => format!("{base}.rpm"),
            ("linux", Kind::Installer) => format!("{base}.deb"),
            ("macos", Kind::Installer) => format!("{base}.pkg"),
            ("linux", Kind::Portable) if self.appimage => format!("{base}.AppImage"),
            ("linux" | "macos", Kind::Portable) => format!("{base}-portable"),
            _ => return None,
        })
    }
}

fn select(
    files: Vec<File>,
    tag: &str,
    version: &str,
    target: Target,
) -> Result<Option<Asset>, Fault> {
    let Some(name) = target.filename(version) else {
        return Ok(None);
    };
    let mut matches = files.into_iter().filter(|file| file.name == name);
    let Some(file) = matches.next() else {
        return Ok(None);
    };
    let url = format!("{REPO}/releases/download/{tag}/{name}");
    if matches.next().is_some()
        || file.state != "uploaded"
        || !(1..=MAX_ASSET).contains(&file.size)
        || file.browser_download_url != url
    {
        return Err(Fault::InvalidAsset);
    }
    let digest = file
        .digest
        .as_deref()
        .and_then(|s| s.strip_prefix("sha256:"))
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or(Fault::InvalidAsset)?
        .to_ascii_lowercase();
    Ok(Some(Asset {
        kind: target.kind,
        name,
        size: file.size,
        url,
        digest,
    }))
}

fn short_project_suffix(text: &str) -> Option<&str> {
    text.strip_prefix("0.")
        .filter(|s| s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit()))
}

// 0.01 through 0.99 represent the initial 0.0.x builds. Never use floats
// for version ordering. Preserve the original spelling for release URLs.
fn comparable(text: &str) -> Result<Version, Fault> {
    if let Some(digits) = short_project_suffix(text) {
        return Ok(Version::new(
            0,
            0,
            digits.parse().map_err(|_| Fault::Metadata)?,
        ));
    }
    Version::parse(text).map_err(|_| Fault::Metadata)
}

const MAX_NOTES: usize = 64 * 1024;

pub(super) fn parse(bytes: &[u8], current: &str, target: Target) -> Result<Check, Fault> {
    let meta: Metadata = serde_json::from_slice(bytes).map_err(|_| Fault::Metadata)?;
    let tag = &meta.tag_name;
    if meta.draft || meta.prerelease || tag.len() > 64 {
        return Err(Fault::Metadata);
    }
    let version = tag.strip_prefix('v').unwrap_or(tag);
    let latest = comparable(version)?;
    let installed = comparable(current)?;
    if !latest.pre.is_empty() {
        return Err(Fault::Metadata);
    }
    if !latest.cmp_precedence(&installed).is_gt() {
        // Both spellings of the same release compare equal, so keep the
        // installed one; otherwise surface the published tag.
        let equal = latest.cmp_precedence(&installed).is_eq();
        return Ok(Check::Current(
            if equal { current } else { version }.to_owned(),
        ));
    }
    // Bounded, without control or direction-override characters. The window keeps
    // one language of it and strips links and markup. The limit is far above a
    // release that carries two languages.
    let notes = meta
        .body
        .unwrap_or_default()
        .chars()
        .filter(|ch| {
            *ch == '\n'
                || !(ch.is_control()
                    || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        })
        .take(MAX_NOTES)
        .collect();
    Ok(Check::Available(Release {
        version: version.to_owned(),
        notes,
        asset: select(meta.assets, tag, version, target)?,
    }))
}
