//! Program icons as GPU images, in a small bounded cache (~256 entries, <1 MB
//! RAM). `system::icons` reads them off the computer; in the page they are
//! asked of the program that serves it and arrive by the next redraw.
use crate::system::icons::Raw;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{theme::ActiveTheme, Icon, Sizable};
use gpui_kit::*;
use std::collections::HashMap;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

const MAX_ICON_ENTRIES: usize = 256;
const MAX_NAME_INDEX: usize = 512;

#[cfg(not(target_arch = "wasm32"))]
const ICON_QUEUE_CAP: usize = 64;

#[cfg(not(target_arch = "wasm32"))]
enum IconEntry {
    Pending,
    Ready(Option<Arc<RenderImage>>),
}

#[cfg(not(target_arch = "wasm32"))]
enum IconJob {
    Path { cache_key: String, path: String },
    Name { name_key: String },
}

#[cfg(not(target_arch = "wasm32"))]
static ICON_GEN: AtomicU64 = AtomicU64::new(0);
#[cfg(not(target_arch = "wasm32"))]
static SEEN_ICON_GEN: AtomicU64 = AtomicU64::new(0);
#[cfg(not(target_arch = "wasm32"))]
static ICON_TX: OnceLock<Option<std::sync::mpsc::SyncSender<IconJob>>> = OnceLock::new();

#[derive(Default)]
struct IconStore {
    #[cfg(not(target_arch = "wasm32"))]
    by_path: HashMap<String, IconEntry>,
    #[cfg(target_arch = "wasm32")]
    by_path: HashMap<String, Option<Arc<RenderImage>>>,
    #[cfg(not(target_arch = "wasm32"))]
    pending_names: std::collections::HashSet<String>,
    name_to_path: HashMap<String, String>,
}

static STORE: OnceLock<Mutex<IconStore>> = OnceLock::new();

fn store() -> &'static Mutex<IconStore> {
    STORE.get_or_init(|| Mutex::new(IconStore::default()))
}

/// Returns `true` once after one or more background icon loads finish so the
/// periodic UI tick triggers a single repaint without blocking rendering.
pub(crate) fn take_updated() -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let current = ICON_GEN.load(Ordering::Acquire);
        let seen = SEEN_ICON_GEN.load(Ordering::Acquire);
        if current != seen {
            SEEN_ICON_GEN.store(current, Ordering::Release);
            return true;
        }
        false
    }
    #[cfg(target_arch = "wasm32")]
    {
        false
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn evict_half_ready(map: &mut HashMap<String, IconEntry>) {
    let remove_count = map.len() / 2;
    let keys: Vec<String> = map
        .iter()
        .filter(|(_, entry)| matches!(entry, IconEntry::Ready(_)))
        .take(remove_count.max(1))
        .map(|(k, _)| k.clone())
        .collect();
    for key in keys {
        map.remove(&key);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn icon_sender() -> Option<&'static std::sync::mpsc::SyncSender<IconJob>> {
    ICON_TX
        .get_or_init(|| {
            let (tx, rx) = std::sync::mpsc::sync_channel::<IconJob>(ICON_QUEUE_CAP);
            let spawned = std::thread::Builder::new()
                .name("proxyfilter-icon-loader".into())
                .spawn(move || {
                    while let Ok(job) = rx.recv() {
                        match job {
                            IconJob::Path { cache_key, path } => {
                                let loaded =
                                    crate::system::icons::extract(&path).and_then(to_image);
                                if let Ok(mut guard) = store().lock() {
                                    guard.by_path.insert(cache_key, IconEntry::Ready(loaded));
                                }
                                ICON_GEN.fetch_add(1, Ordering::Release);
                            }
                            IconJob::Name { name_key } => {
                                let found = crate::system::icons::find_on_path(&name_key);
                                let mut follow_up = None;
                                if let Some(path) = found {
                                    warm_name_index(&name_key, &path);
                                    let cache_key = normalize_key(&path);
                                    if let Ok(mut guard) = store().lock() {
                                        guard.pending_names.remove(&name_key);
                                        if !guard.by_path.contains_key(&cache_key) {
                                            if guard.by_path.len() >= MAX_ICON_ENTRIES {
                                                evict_half_ready(&mut guard.by_path);
                                            }
                                            guard
                                                .by_path
                                                .insert(cache_key.clone(), IconEntry::Pending);
                                            follow_up = Some((cache_key, path));
                                        }
                                    }
                                } else if let Ok(mut guard) = store().lock() {
                                    guard.pending_names.remove(&name_key);
                                }
                                if let Some((cache_key, path)) = follow_up {
                                    let loaded =
                                        crate::system::icons::extract(&path).and_then(to_image);
                                    if let Ok(mut guard) = store().lock() {
                                        guard.by_path.insert(cache_key, IconEntry::Ready(loaded));
                                    }
                                    ICON_GEN.fetch_add(1, Ordering::Release);
                                }
                            }
                        }
                    }
                })
                .is_ok();
            spawned.then_some(tx)
        })
        .as_ref()
}

fn normalize_key(value: &str) -> String {
    value.trim().to_ascii_lowercase()
}

fn extract_basename(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path).trim()
}

/// Drop the decoded images; the next window extracts the few it shows again.
pub(crate) fn release_images() {
    if let Ok(mut guard) = store().lock() {
        guard.by_path = HashMap::new();
        #[cfg(not(target_arch = "wasm32"))]
        guard.pending_names.clear();
    }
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
/// Never performs synchronous disk or shell I/O on native UI threads.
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
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let should_send = store().lock().ok().is_some_and(|mut guard| {
                        if guard.pending_names.len() >= ICON_QUEUE_CAP {
                            return false;
                        }
                        guard.pending_names.insert(name_key.clone())
                    });
                    if should_send {
                        if let Some(tx) = icon_sender() {
                            if tx
                                .try_send(IconJob::Name {
                                    name_key: name_key.clone(),
                                })
                                .is_err()
                            {
                                if let Ok(mut guard) = store().lock() {
                                    guard.pending_names.remove(&name_key);
                                }
                            }
                        }
                    }
                    return None;
                }
                #[cfg(target_arch = "wasm32")]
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
    #[cfg(not(target_arch = "wasm32"))]
    {
        let should_send = {
            let Ok(mut guard) = store().lock() else {
                return None;
            };
            match guard.by_path.get(&cache_key) {
                Some(IconEntry::Ready(img)) => return img.clone(),
                Some(IconEntry::Pending) => return None,
                None => {
                    if guard.by_path.len() >= MAX_ICON_ENTRIES {
                        evict_half_ready(&mut guard.by_path);
                    }
                    guard.by_path.insert(cache_key.clone(), IconEntry::Pending);
                    true
                }
            }
        };
        if should_send {
            if let Some(tx) = icon_sender() {
                if tx
                    .try_send(IconJob::Path {
                        cache_key: cache_key.clone(),
                        path: candidate,
                    })
                    .is_err()
                {
                    if let Ok(mut guard) = store().lock() {
                        guard.by_path.remove(&cache_key);
                    }
                }
            } else if let Ok(mut guard) = store().lock() {
                guard.by_path.remove(&cache_key);
            }
        }
        None
    }
    #[cfg(target_arch = "wasm32")]
    {
        if let Ok(guard) = store().lock() {
            if let Some(cached) = guard.by_path.get(&cache_key) {
                return cached.clone();
            }
        }

        let extracted = load(&candidate, cache_key.clone());
        if let Ok(mut guard) = store().lock() {
            if guard.by_path.len() >= MAX_ICON_ENTRIES {
                guard.by_path.clear();
            }
            guard.by_path.insert(cache_key, extracted.clone());
        }
        extracted
    }
}

/// Render a crisp `size_px x size_px` application icon with a clean themed fallback badge.
pub(crate) fn app_icon(
    process_path: &str,
    process_name: &str,
    size_px: f32,
    cx: &App,
) -> AnyElement {
    icon_image(resolve(process_path, process_name), size_px, cx)
}

/// Draw a preloaded image or the standard fallback without doing file I/O.
pub(crate) fn icon_image(image: Option<Arc<RenderImage>>, size_px: f32, cx: &App) -> AnyElement {
    if let Some(image) = image {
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

/// The page cannot search the computer's PATH: the server does, from the name.
#[cfg(target_arch = "wasm32")]
fn lookup_executable_on_path(bare_name: &str) -> Option<String> {
    (!bare_name.is_empty()).then(|| bare_name.to_owned())
}

#[cfg(target_arch = "wasm32")]
fn load(path: &str, cache_key: String) -> Option<Arc<RenderImage>> {
    crate::system::icons::request(path, move |found| {
        let image = found.and_then(to_image);
        if let (Some(image), Ok(mut guard)) = (image, store().lock()) {
            guard.by_path.insert(cache_key, Some(image));
            drop(guard);
            crate::core::wake_ui();
        }
    });
    None
}

fn to_image(raw: Raw) -> Option<Arc<RenderImage>> {
    match raw {
        Raw::Bgra {
            width,
            height,
            pixels,
        } => {
            let buffer = image::RgbaImage::from_raw(width, height, pixels)?;
            Some(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
        }
        Raw::Png(bytes) => decode_png_icon(&bytes),
    }
}

/// Decode a bounded PNG icon into GPUI's BGRA `RenderImage` format.
fn decode_png_icon(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    use image::{imageops::FilterType, Frame, ImageFormat, RgbaImage};

    const MAX_PNG_BYTES: usize = 2 * 1024 * 1024;
    if bytes.is_empty() || bytes.len() > MAX_PNG_BYTES {
        return None;
    }
    let decoded = image::load_from_memory_with_format(bytes, ImageFormat::Png).ok()?;
    let (w, h) = (decoded.width(), decoded.height());
    if w == 0 || h == 0 || w > 1024 || h > 1024 {
        return None;
    }
    let rgba = if w > 48 || h > 48 {
        decoded
            .resize_exact(32, 32, FilterType::Triangle)
            .into_rgba8()
    } else {
        decoded.into_rgba8()
    };
    let (rw, rh) = rgba.dimensions();
    let mut pixels = rgba.into_raw();
    // GPUI uploads RenderImage frame bytes as BGRA; swap R/B and zero RGB on
    // fully transparent pixels to avoid fringes under GPU filtering.
    for px_color in pixels.as_chunks_mut::<4>().0 {
        if px_color[3] == 0 {
            px_color[0] = 0;
            px_color[1] = 0;
            px_color[2] = 0;
        } else {
            px_color.swap(0, 2);
        }
    }
    let buffer = RgbaImage::from_raw(rw, rh, pixels)?;
    Some(Arc::new(RenderImage::new(vec![Frame::new(buffer)])))
}

#[cfg(test)]
mod tests {
    use super::{decode_png_icon, store, warm_name_index};

    #[test]
    fn name_index_normalizes_and_resolves_windows_paths() {
        warm_name_index("TestApp.EXE", r"C:\NonExistent\TestApp.exe");
        let guard = store().lock().expect("lock icon store");
        assert_eq!(
            guard.name_to_path.get("testapp.exe").map(String::as_str),
            Some(r"C:\NonExistent\TestApp.exe")
        );
    }

    #[test]
    fn a_png_icon_decodes_and_nothing_does_not() {
        let logo = include_bytes!("../../resources/icons/logo-128.png");
        assert!(decode_png_icon(logo).is_some());
        assert!(decode_png_icon(&[]).is_none());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn resolve_does_not_block_on_cache_miss_and_settles_async() {
        let path = r"C:\NonExistent\AsyncIconProbe.exe";
        let key = super::normalize_key(path);
        let started = std::time::Instant::now();
        assert!(super::resolve(path, "AsyncIconProbe.exe").is_none());
        assert!(
            started.elapsed() < std::time::Duration::from_millis(50),
            "resolve must return immediately on cache miss"
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            let ready = store().lock().ok().is_some_and(|guard| {
                matches!(guard.by_path.get(&key), Some(super::IconEntry::Ready(_)))
            });
            if ready {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "background icon loader did not settle cache entry"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(super::take_updated());
    }
}
