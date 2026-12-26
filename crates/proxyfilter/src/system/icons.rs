//! A program's own icon, as pixels or a PNG, for the window to draw and for
//! the web console to send to its page.

#[cfg(target_os = "linux")]
use std::collections::HashMap;
#[cfg(target_os = "linux")]
use std::sync::OnceLock;

/// Each system produces one of the two.
#[allow(dead_code)]
pub(crate) enum Raw {
    /// Rows from the top, as the graphics card takes them.
    Bgra {
        width: u32,
        height: u32,
        pixels: Vec<u8>,
    },
    Png(Vec<u8>),
}

fn normalize_key(value: &str) -> String {
    value.trim().to_ascii_lowercase()
}

fn extract_basename(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path).trim()
}

#[cfg(windows)]
pub(crate) fn find_on_path(bare_name: &str) -> Option<String> {
    if bare_name.is_empty()
        || bare_name.contains(['\\', '/', '*', '?', ':'])
        || !bare_name.ends_with(".exe")
    {
        return None;
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let full = dir.join(bare_name);
        if full.is_file() {
            return full.to_str().map(str::to_owned);
        }
    }
    None
}

#[cfg(unix)]
pub(crate) fn find_on_path(bare_name: &str) -> Option<String> {
    use std::os::unix::fs::PermissionsExt;

    if bare_name.is_empty() || bare_name.contains(['\\', '/', '*', '?', ':']) {
        return None;
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let full = dir.join(bare_name);
        if let Ok(meta) = std::fs::metadata(&full) {
            if meta.is_file() && (meta.permissions().mode() & 0o111 != 0) {
                return full.to_str().map(str::to_owned);
            }
        }
    }
    None
}

#[cfg(not(any(windows, unix)))]
pub(crate) fn find_on_path(_bare_name: &str) -> Option<String> {
    None
}

#[cfg(windows)]
pub(crate) fn extract(path: &str) -> Option<Raw> {
    use std::ffi::OsStr;
    use std::mem::{size_of, zeroed};
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr::null_mut;
    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC,
        BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };
    use windows_sys::Win32::UI::Shell::{
        ExtractIconExW, SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

    if !Path::new(path).exists() {
        return None;
    }

    let wide: Vec<u16> = OsStr::new(path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let mut shfi: SHFILEINFOW = zeroed();
        let mut hicon: HICON = null_mut();
        if SHGetFileInfoW(
            wide.as_ptr(),
            0,
            &mut shfi,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        ) != 0
            && !shfi.hIcon.is_null()
        {
            hicon = shfi.hIcon;
        } else {
            let mut large: HICON = null_mut();
            let mut small: HICON = null_mut();
            let count = ExtractIconExW(wide.as_ptr(), 0, &mut large, &mut small, 1);
            if count > 0 {
                if !large.is_null() {
                    hicon = large;
                    if !small.is_null() {
                        DestroyIcon(small);
                    }
                } else if !small.is_null() {
                    hicon = small;
                }
            }
        }
        if hicon.is_null() {
            return None;
        }

        let mut icon_info: ICONINFO = zeroed();
        let got_info = GetIconInfo(hicon, &mut icon_info) != 0;
        DestroyIcon(hicon);
        if !got_info {
            return None;
        }

        let result = (|| -> Option<Raw> {
            if icon_info.hbmColor.is_null() {
                return None;
            }
            let mut bmp: BITMAP = zeroed();
            if GetObjectW(
                icon_info.hbmColor,
                size_of::<BITMAP>() as i32,
                (&mut bmp as *mut BITMAP).cast(),
            ) == 0
            {
                return None;
            }
            let width = bmp.bmWidth;
            let height = bmp.bmHeight.abs();
            if width <= 0 || height <= 0 || width > 256 || height > 256 {
                return None;
            }

            let screen_dc = GetDC(null_mut());
            if screen_dc.is_null() {
                return None;
            }
            let mem_dc = CreateCompatibleDC(screen_dc);
            if mem_dc.is_null() {
                ReleaseDC(null_mut(), screen_dc);
                return None;
            }

            let mut pixels = vec![0u8; (width as usize) * (height as usize) * 4];
            let mut bmi: BITMAPINFO = zeroed();
            bmi.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..zeroed()
            };
            let copied = GetDIBits(
                mem_dc,
                icon_info.hbmColor,
                0,
                height as u32,
                pixels.as_mut_ptr().cast(),
                &mut bmi,
                DIB_RGB_COLORS,
            );
            if copied != height {
                DeleteDC(mem_dc);
                ReleaseDC(null_mut(), screen_dc);
                return None;
            }

            let has_alpha = pixels.as_chunks::<4>().0.iter().any(|p| p[3] != 0);
            if !has_alpha && !icon_info.hbmMask.is_null() {
                let mut mask_pixels = vec![0u8; (width as usize) * (height as usize) * 4];
                let mut mask_bmi: BITMAPINFO = zeroed();
                mask_bmi.bmiHeader = BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..zeroed()
                };
                if GetDIBits(
                    mem_dc,
                    icon_info.hbmMask,
                    0,
                    height as u32,
                    mask_pixels.as_mut_ptr().cast(),
                    &mut mask_bmi,
                    DIB_RGB_COLORS,
                ) == height
                {
                    for (px_color, px_mask) in pixels
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(mask_pixels.as_chunks::<4>().0.iter())
                    {
                        px_color[3] = if px_mask[0] == 0 { 255 } else { 0 };
                    }
                } else {
                    for px_color in pixels.as_chunks_mut::<4>().0 {
                        px_color[3] = 255;
                    }
                }
            }

            DeleteDC(mem_dc);
            ReleaseDC(null_mut(), screen_dc);

            // Prevent dark/bright fringes on transparent borders during GPU filtering.
            for px_color in pixels.as_chunks_mut::<4>().0 {
                if px_color[3] == 0 {
                    px_color[0] = 0;
                    px_color[1] = 0;
                    px_color[2] = 0;
                }
            }

            Some(Raw::Bgra {
                width: width as u32,
                height: height as u32,
                pixels,
            })
        })();

        if !icon_info.hbmColor.is_null() {
            DeleteObject(icon_info.hbmColor);
        }
        if !icon_info.hbmMask.is_null() {
            DeleteObject(icon_info.hbmMask);
        }
        result
    }
}

/// Extract the enclosing `.app` bundle path on macOS when given a binary inside
/// `Foo.app/Contents/MacOS/Foo`, so `NSWorkspace` returns the bundle's real icon.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn macos_icon_target(path: &str) -> &str {
    let lower = path.to_ascii_lowercase();
    if let Some(idx) = lower.rfind(".app/") {
        return &path[..idx + 4];
    }
    path
}

/// Parse `[Desktop Entry]` `Exec=` basename and `Icon=` value from a Linux `.desktop` file.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn parse_desktop_entry(text: &str) -> Option<(String, String)> {
    let mut in_entry = false;
    let mut exec_bin: Option<String> = None;
    let mut icon: Option<String> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        if let Some(val) = line.strip_prefix("Exec=") {
            exec_bin = exec_basename(val);
        } else if let Some(val) = line.strip_prefix("Icon=") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                icon = Some(trimmed.to_owned());
            }
        }
    }
    Some((exec_bin?, icon?))
}

#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn exec_basename(exec: &str) -> Option<String> {
    let mut rest = exec.trim();
    loop {
        if rest.is_empty() {
            return None;
        }
        let token = if let Some(after_quote) = rest.strip_prefix('"') {
            let end = after_quote.find('"')?;
            let tok = &after_quote[..end];
            rest = after_quote[end + 1..].trim_start();
            tok
        } else {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let tok = &rest[..end];
            rest = rest[end..].trim_start();
            tok
        };
        let base = extract_basename(token);
        if base.eq_ignore_ascii_case("env") || token.contains('=') {
            continue;
        }
        let key = normalize_key(base);
        return (!key.is_empty()).then_some(key);
    }
}

#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn linux_icon_candidates(
    icon_name: &str,
    data_dirs: &[std::path::PathBuf],
) -> Vec<std::path::PathBuf> {
    use std::path::PathBuf;

    let trimmed = icon_name.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let as_path = PathBuf::from(trimmed);
    if as_path.is_absolute() {
        if trimmed.to_ascii_lowercase().ends_with(".png") {
            return vec![as_path];
        }
        return Vec::new();
    }
    let stem = trimmed
        .strip_suffix(".png")
        .or_else(|| trimmed.strip_suffix(".PNG"))
        .unwrap_or(trimmed);
    if stem.contains(['/', '\\']) || stem.contains("..") {
        return Vec::new();
    }
    let filename = format!("{stem}.png");
    let mut out = Vec::new();
    for dir in data_dirs {
        for size in ["48x48", "32x32", "64x64", "128x128"] {
            out.push(
                dir.join("icons/hicolor")
                    .join(size)
                    .join("apps")
                    .join(&filename),
            );
        }
        out.push(dir.join("pixmaps").join(&filename));
    }
    out
}

#[cfg(target_os = "linux")]
pub(crate) fn linux_data_dirs() -> Vec<std::path::PathBuf> {
    use std::path::PathBuf;

    let mut dirs = Vec::new();
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from) {
        if xdg.is_absolute() {
            dirs.push(xdg);
        }
    } else if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        dirs.push(home.join(".local/share"));
    }
    if let Some(raw) = std::env::var_os("XDG_DATA_DIRS") {
        for dir in std::env::split_paths(&raw) {
            if dir.is_absolute() && !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
    }
    for fallback in ["/usr/local/share", "/usr/share"] {
        let p = PathBuf::from(fallback);
        if !dirs.contains(&p) {
            dirs.push(p);
        }
    }
    dirs
}

#[cfg(target_os = "linux")]
fn linux_desktop_icon_index() -> &'static HashMap<String, String> {
    static INDEX: OnceLock<HashMap<String, String>> = OnceLock::new();
    INDEX.get_or_init(|| {
        const MAX_FILES: usize = 1024;
        const MAX_DESKTOP_BYTES: u64 = 64 * 1024;
        let mut map = HashMap::new();
        let mut scanned = 0usize;
        for dir in linux_data_dirs() {
            let Ok(entries) = std::fs::read_dir(dir.join("applications")) else {
                continue;
            };
            for entry in entries.flatten() {
                if scanned >= MAX_FILES {
                    return map;
                }
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
                    continue;
                }
                scanned += 1;
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                if !meta.is_file() || meta.len() > MAX_DESKTOP_BYTES {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                if let Some((bin, icon)) = parse_desktop_entry(&text) {
                    map.entry(bin).or_insert(icon);
                }
            }
        }
        map
    })
}

#[cfg(target_os = "linux")]
pub(crate) fn extract(path: &str) -> Option<Raw> {
    let base = normalize_key(extract_basename(path));
    if base.is_empty() {
        return None;
    }
    let data_dirs = linux_data_dirs();
    let icon_name = linux_desktop_icon_index()
        .get(&base)
        .map(String::as_str)
        .unwrap_or(base.as_str());
    for candidate in linux_icon_candidates(icon_name, &data_dirs) {
        if let Ok(meta) = std::fs::metadata(&candidate) {
            if meta.is_file() && meta.len() <= 2 * 1024 * 1024 {
                if let Ok(bytes) = std::fs::read(&candidate) {
                    if bytes.starts_with(b"\x89PNG") {
                        return Some(Raw::Png(bytes));
                    }
                }
            }
        }
    }
    None
}

#[cfg(target_os = "macos")]
pub(crate) fn extract(path: &str) -> Option<Raw> {
    use objc2::runtime::AnyObject;
    use objc2_app_kit::{
        NSBitmapImageFileType, NSBitmapImageRep, NSBitmapImageRepPropertyKey, NSWorkspace,
    };
    use objc2_foundation::{NSDictionary, NSSize, NSString};

    let target = macos_icon_target(path);
    if !std::path::Path::new(target).exists() {
        return None;
    }
    let workspace = NSWorkspace::sharedWorkspace();
    let image = workspace.iconForFile(&NSString::from_str(target));
    image.setSize(NSSize {
        width: 32.0,
        height: 32.0,
    });
    let tiff = image.TIFFRepresentation()?;
    let rep = NSBitmapImageRep::imageRepWithData(&tiff)?;
    let props: objc2::rc::Retained<NSDictionary<NSBitmapImageRepPropertyKey, AnyObject>> =
        NSDictionary::new();
    // SAFETY: `NSBitmapImageFileType::PNG` requires no property entries.
    let png =
        unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &props) }?;
    Some(Raw::Png(png.to_vec()))
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub(crate) fn extract(_path: &str) -> Option<Raw> {
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn desktop_entry_and_macos_bundle_helpers_resolve_cleanly() {
        let entry = "[Desktop Entry]\nName=Firefox\nExec=env MOZ_ENABLE_WAYLAND=1 /usr/lib/firefox/firefox %u\nIcon=firefox\n[Desktop Action new]\nExec=other\nIcon=wrong\n";
        assert_eq!(
            super::parse_desktop_entry(entry),
            Some(("firefox".to_owned(), "firefox".to_owned()))
        );
        let quoted =
            "[Desktop Entry]\nExec=\"/opt/My App/my-app\" --flag\nIcon=/opt/My App/icon.png\n";
        assert_eq!(
            super::parse_desktop_entry(quoted),
            Some(("my-app".to_owned(), "/opt/My App/icon.png".to_owned()))
        );
        let dirs = [std::path::PathBuf::from("/usr/share")];
        let candidates = super::linux_icon_candidates("firefox", &dirs);
        assert!(candidates
            .iter()
            .any(|p| p.ends_with("icons/hicolor/48x48/apps/firefox.png")));
        assert!(super::linux_icon_candidates("../escape", &dirs).is_empty());
        assert_eq!(
            super::macos_icon_target(
                "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
            ),
            "/Applications/Google Chrome.app"
        );
        assert_eq!(
            super::macos_icon_target("/usr/local/bin/curl"),
            "/usr/local/bin/curl"
        );
    }

    #[cfg(windows)]
    #[test]
    fn extracts_icon_from_system_executable() {
        let exe =
            std::env::var("ComSpec").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".into());
        if std::path::Path::new(&exe).exists() {
            assert!(
                super::extract(&exe).is_some(),
                "expected Win32 icon from {exe}"
            );
        }
        // Bare executable name on PATH resolves to its full path.
        let ps = super::find_on_path("powershell.exe").expect("powershell on PATH");
        assert!(
            super::extract(&ps).is_some(),
            "expected Win32 icon from {ps}"
        );
    }
}
