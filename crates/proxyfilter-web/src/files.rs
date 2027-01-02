//! Files in a browser: saving is a download, and opening asks the browser for a
//! file, whose contents are then held here under its name.

use parking_lot::Mutex;
use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::oneshot;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{FileReader, HtmlAnchorElement, HtmlInputElement};

/// The profile and bundle limits are far below this.
const MAX_PICKED: f64 = 16.0 * 1024.0 * 1024.0;
/// Delay before revoking download object URLs so Safari/Firefox finish starting downloads.
const BLOB_REVOKE_DELAY_MS: i32 = 5_000;

static NEXT_PICK: AtomicU64 = AtomicU64::new(1);
static PICKED: Mutex<Option<HashMap<PathBuf, Arc<[u8]>>>> = Mutex::new(None);

fn synthetic_pick_path(file_name: &str) -> PathBuf {
    let id = NEXT_PICK.fetch_add(1, Ordering::Relaxed);
    let clean = file_name
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty() && *s != "." && *s != "..")
        .unwrap_or("file");
    PathBuf::from(format!("/picked/{id}")).join(clean)
}

/// Hand `bytes` to the browser as a download called like `path`.
pub(crate) fn save(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or(io::ErrorKind::InvalidInput)?;
    download(name, bytes).map_err(|_| io::Error::other("download"))
}

fn download(name: &str, bytes: &[u8]) -> Result<(), JsValue> {
    let window = web_sys::window().ok_or(JsValue::NULL)?;
    let document = window.document().ok_or(JsValue::NULL)?;
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
    let blob = web_sys::Blob::new_with_u8_array_sequence(&parts)?;
    let address = web_sys::Url::create_object_url_with_blob(&blob)?;
    let link: HtmlAnchorElement = document.create_element("a")?.unchecked_into();
    link.set_href(&address);
    link.set_download(name);
    link.click();
    let revoke_url = address.clone();
    let revoke = Closure::once_into_js(move || {
        let _ = web_sys::Url::revoke_object_url(&revoke_url);
    });
    if window
        .set_timeout_with_callback_and_timeout_and_arguments_0(
            revoke.unchecked_ref(),
            BLOB_REVOKE_DELAY_MS,
        )
        .is_err()
    {
        let _ = web_sys::Url::revoke_object_url(&address);
    }
    Ok(())
}

type Answer = Arc<Mutex<Option<oneshot::Sender<Option<PathBuf>>>>>;

fn answer(with: &Answer, path: Option<PathBuf>) {
    if let Some(done) = with.lock().take() {
        let _ = done.send(path);
    }
}

/// Ask the browser for a file. Call it while handling the click that asked,
/// or the browser refuses to show its dialog. `None` when nothing is chosen.
pub(crate) fn pick() -> impl Future<Output = Option<PathBuf>> + Send + 'static {
    let (done, chosen) = oneshot::channel();
    let answered: Answer = Arc::new(Mutex::new(Some(done)));
    if show_picker(answered.clone()).is_err() {
        answer(&answered, None);
    }
    async move { chosen.await.ok().flatten() }
}

fn show_picker(answered: Answer) -> Result<(), JsValue> {
    let window = web_sys::window().ok_or(JsValue::NULL)?;
    let document = window.document().ok_or(JsValue::NULL)?;
    let input: HtmlInputElement = document.create_element("input")?.unchecked_into();
    input.set_type("file");

    let (field, on_change) = (input.clone(), answered.clone());
    let changed = Closure::once_into_js(move || {
        let Some(file) = field.files().and_then(|files| files.get(0)) else {
            return answer(&on_change, None);
        };
        // Claim the answer now, so the focus watch below does not take it.
        let Some(done) = on_change.lock().take() else {
            return;
        };
        if file.size() > MAX_PICKED {
            let _ = done.send(None);
            return;
        }
        let Ok(reader) = FileReader::new() else {
            let _ = done.send(None);
            return;
        };
        if reader.read_as_array_buffer(&file).is_err() {
            let _ = done.send(None);
            return;
        }
        let path = synthetic_pick_path(&file.name());
        let finished = reader.clone();
        let loaded = Closure::once_into_js(move || {
            let bytes = finished
                .result()
                .ok()
                .and_then(|value| value.dyn_into::<js_sys::ArrayBuffer>().ok())
                .map(|buffer| {
                    let buffer: JsValue = buffer.into();
                    js_sys::Uint8Array::new(&buffer).to_vec()
                })
                .filter(|bytes| (bytes.len() as f64) <= MAX_PICKED);
            let Some(bytes) = bytes else {
                let _ = done.send(None);
                return;
            };
            PICKED
                .lock()
                .get_or_insert_with(HashMap::new)
                .insert(path.clone(), bytes.into());
            let _ = done.send(Some(path));
        });
        reader.set_onloadend(Some(loaded.unchecked_ref()));
    });
    input.set_onchange(Some(changed.unchecked_ref()));

    // Chrome 109 says nothing when the dialog is dismissed. The page getting
    // the focus back with no file a moment later means just that.
    let timer = window.clone();
    let shown = input.clone();
    let focused = Closure::once_into_js(move || {
        let gave_up = Closure::once_into_js(move || {
            // Still unanswered, so `changed` has not run: run it with no file,
            // which answers and frees it.
            let unanswered = answered.lock().is_some();
            if unanswered {
                if let Ok(event) = web_sys::Event::new("change") {
                    let _ = input.dispatch_event(&event);
                }
                input.set_onchange(None);
            }
        });
        let _ = timer
            .set_timeout_with_callback_and_timeout_and_arguments_0(gave_up.unchecked_ref(), 1000);
    });
    let options = web_sys::AddEventListenerOptions::new();
    options.set_once(true);
    window.add_event_listener_with_callback_and_add_event_listener_options(
        "focus",
        focused.unchecked_ref(),
        &options,
    )?;
    shown.click();
    Ok(())
}

/// Read a file the browser handed over, releasing its buffer once consumed.
pub(crate) fn open(path: &Path) -> io::Result<io::Cursor<Arc<[u8]>>> {
    PICKED
        .lock()
        .as_mut()
        .and_then(|picked| picked.remove(path))
        .map(io::Cursor::new)
        .ok_or_else(|| io::ErrorKind::NotFound.into())
}
