//! Accept only final SemVer releases and the exact artifacts produced by our packagers.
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
            "aarch64" if self.os != "windows" => "arm64",
            _ => return None,
        };
        let base = format!("ProxyFilterGUI-{version}-{}-{arch}", self.os);
        Some(match (self.os, self.kind) {
            ("windows", Kind::Installer) => format!("ProxyFilterGUI-Setup-{version}.exe"),
            ("windows", Kind::Portable) => format!("{base}-portable.exe"),
            ("linux", Kind::Installer) => format!("{base}.deb"),
            ("macos", Kind::Installer) => format!("{base}.pkg"),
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

pub(super) fn parse(bytes: &[u8], current: &str, target: Target) -> Result<Check, Fault> {
    let meta: Metadata = serde_json::from_slice(bytes).map_err(|_| Fault::Metadata)?;
    let tag = &meta.tag_name;
    if meta.draft || meta.prerelease || tag.len() > 64 {
        return Err(Fault::Metadata);
    }
    let version = tag.strip_prefix('v').unwrap_or(tag);
    let latest = Version::parse(version).map_err(|_| Fault::Metadata)?;
    let current = Version::parse(current).map_err(|_| Fault::Metadata)?;
    if !latest.pre.is_empty() {
        return Err(Fault::Metadata);
    }
    if !latest.cmp_precedence(&current).is_gt() {
        return Ok(Check::Current(version.to_owned()));
    }
    // Render release notes as bounded plain text, without executable links or markup.
    let notes = meta
        .body
        .unwrap_or_default()
        .chars()
        .filter(|ch| {
            *ch == '\n'
                || !(ch.is_control()
                    || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        })
        .take(1200)
        .collect();
    Ok(Check::Available(Release {
        version: version.to_owned(),
        notes,
        asset: select(meta.assets, tag, version, target)?,
    }))
}
