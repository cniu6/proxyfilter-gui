//! Native executable icon extraction and bounded in-memory GPU image cache.
//! Extracts crisp Windows `.exe` icons via Shell/User32/GDI32 into BGRA `RenderImage`s
//! with zero GDI leaks and a small bounded cache (~256 entries, <1 MB RAM).
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{theme::ActiveTheme, Icon, Sizable};
use gpui_kit::*;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

const MAX_ICON_ENTRIES: usize = 256;
const MAX_NAME_INDEX: usize = 512;

#[derive(Default)]
struct IconStore {
    by_path: HashMap<String, Option<Arc<RenderImage>>>,
    name_to_path: HashMap<String, String>,
}

static STORE: OnceLock<Mutex<IconStore>> = OnceLock::new();

fn store() -> &'static Mutex<IconStore> {
    STORE.get_or_init(|| Mutex::new(IconStore::default()))
}

fn normalize_key(value: &str) -> String {
    value.trim().to_ascii_lowercase()
}

fn extract_basename(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path).trim()
}

/// Record a known `process_name -> full_path` mapping so rules and summaries that
/// only carry an executable name can still resolve its real application icon.
pub(crate) fn warm_name_index(process_name: &str, process_path: &str) {
    let path_trimmed = process_path.trim();
    if path_trimmed.is_empty() || (!path_trimmed.contains('\\') && !path_trimmed.contains('/')) {
        return;
    }
    let name_key = if !process_name.trim().is_empty() {
        normalize_key(process_name)
    } else {
        normalize_key(extract_basename(path_trimmed))
    };
    if name_key.is_empty() {
        return;
    }
    if let Ok(mut guard) = store().lock() {
        if guard.name_to_path.len() >= MAX_NAME_INDEX && !guard.name_to_path.contains_key(&name_key)
        {
            guard.name_to_path.clear();
        }
        guard.name_to_path.insert(name_key, path_trimmed.to_owned());
    }
}

/// Resolve (and cache) the executable icon for a process path or fallback name.
pub(crate) fn resolve(process_path: &str, process_name: &str) -> Option<Arc<RenderImage>> {
    let mut candidate = process_path.trim().to_owned();
    let has_sep = candidate.contains('\\') || candidate.contains('/');
    if !candidate.is_empty() && has_sep {
        warm_name_index(process_name, &candidate);
    } else {
        candidate.clear();
        if !process_name.trim().is_empty() {
            let name_key = normalize_key(extract_basename(process_name));
            if let Ok(guard) = store().lock() {
                if let Some(known) = guard.name_to_path.get(&name_key) {
                    candidate = known.clone();
                }
            }
            if candidate.is_empty() {
                if let Some(found) = lookup_executable_on_path(&name_key) {
                    warm_name_index(process_name, &found);
                    candidate = found;
                }
            }
        }
    }

    if candidate.is_empty() {
        return None;
    }
    let cache_key = normalize_key(&candidate);
    if let Ok(guard) = store().lock() {
        if let Some(cached) = guard.by_path.get(&cache_key) {
            return cached.clone();
        }
    }

    let extracted = extract_exe_icon(&candidate);
    if let Ok(mut guard) = store().lock() {
        if guard.by_path.len() >= MAX_ICON_ENTRIES {
            guard.by_path.clear();
        }
        guard.by_path.insert(cache_key, extracted.clone());
    }
    extracted
}

/// Render a crisp `size_px x size_px` application icon with a clean themed fallback badge.
pub(crate) fn app_icon(
    process_path: &str,
    process_name: &str,
    size_px: f32,
    cx: &App,
) -> AnyElement {
    if let Some(image) = resolve(process_path, process_name) {
        return img(image)
            .w(px(size_px))
            .h(px(size_px))
            .rounded(px(3.))
            .flex_shrink_0()
            .into_any_element();
    }
    let theme = cx.theme();
    let glyph = (size_px - 5.).clamp(9., 16.);
    div()
        .w(px(size_px))
        .h(px(size_px))
        .rounded(px(4.))
        .bg(theme.muted)
        .border_1()
        .border_color(theme.border.opacity(0.6))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .child(
            Icon::new(AssetIcon::Cpu)
                .with_size(px(glyph))
                .text_color(theme.muted_foreground),
        )
        .into_any_element()
}

#[cfg(windows)]
fn lookup_executable_on_path(bare_name: &str) -> Option<String> {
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

#[cfg(not(windows))]
fn lookup_executable_on_path(_bare_name: &str) -> Option<String> {
    None
}

#[cfg(windows)]
fn extract_exe_icon(path: &str) -> Option<Arc<RenderImage>> {
    use image::{Frame, RgbaImage};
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

        let result = (|| -> Option<Arc<RenderImage>> {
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

            // GPUI uploads RenderImage frame bytes as BGRA, matching GDI BI_RGB output.
            let buffer = RgbaImage::from_raw(width as u32, height as u32, pixels)?;
            Some(Arc::new(RenderImage::new(vec![Frame::new(buffer)])))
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

#[cfg(not(windows))]
fn extract_exe_icon(_path: &str) -> Option<Arc<RenderImage>> {
    None
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    use super::resolve;
    use super::{store, warm_name_index};

    #[test]
    fn name_index_normalizes_and_resolves_windows_paths() {
        warm_name_index("TestApp.EXE", r"C:\NonExistent\TestApp.exe");
        let guard = store().lock().expect("lock icon store");
        assert_eq!(
            guard.name_to_path.get("testapp.exe").map(String::as_str),
            Some(r"C:\NonExistent\TestApp.exe")
        );
    }

    #[cfg(windows)]
    #[test]
    fn extracts_icon_from_system_executable() {
        let exe =
            std::env::var("ComSpec").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".into());
        if std::path::Path::new(&exe).exists() {
            let icon = resolve(&exe, "cmd.exe");
            assert!(icon.is_some(), "expected Win32 icon from {exe}");
        }
        // Bare executable name on PATH resolves its full path and extracts a real icon.
        let ps = resolve("powershell.exe", "powershell.exe");
        assert!(
            ps.is_some(),
            "expected Win32 icon for bare powershell.exe via PATH"
        );
    }
}
