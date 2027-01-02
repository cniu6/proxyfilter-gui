//! Calls to the program that serves this page.
//!
//! The desktop code asks its core and gets an answer in the same breath, so
//! these calls wait for theirs too. The server is normally on this computer.

use crate::problem::Problem;
use anyhow::{anyhow, Result};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::JsCast;
use web_sys::XmlHttpRequest;

/// Cap leaked interned codes/messages so an unbounded stream of distinct errors
/// cannot grow WASM memory without limit.
const MAX_KEPT_ENTRIES: usize = 128;
const MAX_KEPT_BYTES: usize = 16 * 1024;
const FALLBACK_CODE: &str = "PF0000";
/// Timeout for async browser RPCs so half-open connections cannot wedge polling
/// or serialized preference writes forever.
const ASYNC_TIMEOUT_MS: u32 = 30_000;

struct Kept {
    entries: BTreeSet<&'static str>,
    bytes: usize,
}

impl Kept {
    const fn new() -> Self {
        Self {
            entries: BTreeSet::new(),
            bytes: 0,
        }
    }

    fn intern(&mut self, text: &str) -> Option<&'static str> {
        if let Some(&known) = self.entries.get(text) {
            return Some(known);
        }
        if self.entries.len() >= MAX_KEPT_ENTRIES
            || self.bytes.saturating_add(text.len()) > MAX_KEPT_BYTES
        {
            return None;
        }
        let known: &'static str = Box::leak(text.to_owned().into_boxed_str());
        self.entries.insert(known);
        self.bytes = self.bytes.saturating_add(known.len());
        Some(known)
    }
}

thread_local! {
    /// Distinct codes and sentences seen, bounded to avoid unbounded leaks.
    static KEPT: RefCell<Kept> = const { RefCell::new(Kept::new()) };
}

fn kept_or(text: &str, fallback: &'static str) -> &'static str {
    KEPT.with_borrow_mut(|all| all.intern(text).unwrap_or(fallback))
}

thread_local! {
    /// A label is a plain function, so each sentence gets a fixed numbered slot.
    /// Existing slots are never overwritten so earlier `Problem` values keep
    /// their original text.
    static SENTENCES: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
}

macro_rules! labels {
    ($($index:literal)*) => {
        [$({
            fn label() -> &'static str {
                SENTENCES.with_borrow(|all| all.get($index).copied().unwrap_or_default())
            }
            label as fn() -> &'static str
        }),*]
    };
}

/// Distinct server messages kept with their own text; overflow uses a fixed
/// static fallback without overwriting earlier slots.
const LABELS: [fn() -> &'static str; 64] = labels!(
    0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31
    32 33 34 35 36 37 38 39 40 41 42 43 44 45 46 47 48 49 50 51 52 53 54 55 56 57 58 59 60 61 62 63
);

/// A problem the server reported, with its own code and words.
pub(crate) fn problem(code: &str, text: &str) -> Problem {
    let label: fn() -> &'static str = SENTENCES.with_borrow_mut(|all| {
        if let Some(index) = all.iter().position(|&known| known == text) {
            return LABELS[index];
        }
        if all.len() >= LABELS.len() {
            return crate::i18n::web::unreachable;
        }
        let Some(interned) = KEPT.with_borrow_mut(|kept| kept.intern(text)) else {
            return crate::i18n::web::unreachable;
        };
        all.push(interned);
        LABELS[all.len() - 1]
    });
    Problem::new(label, kept_or(code, FALLBACK_CODE))
}

fn refusal(code: &str, text: &str) -> anyhow::Error {
    anyhow!(problem(code, text))
}

/// `PF1111`: the server did not answer as expected.
fn unreachable() -> anyhow::Error {
    anyhow!(Problem::new(crate::i18n::web::unreachable, "PF1111"))
}

/// Start a request; `wait` says whether to hold the page until it is answered.
fn begin(method: &str, params: &Value, wait: bool) -> Result<XmlHttpRequest> {
    let request = XmlHttpRequest::new().map_err(|_| unreachable())?;
    request
        // Relative: the page lives under the console's secret entry path.
        .open_with_async("POST", "api/call", !wait)
        .and_then(|()| request.set_request_header("Content-Type", "application/json"))
        .and_then(|()| request.set_request_header("X-ProxyFilter", "1"))
        .map_err(|_| unreachable())?;
    if !wait {
        request.set_timeout(ASYNC_TIMEOUT_MS);
    }
    let body = json!({ "method": method, "params": params }).to_string();
    request
        .send_with_opt_str(Some(&body))
        .map_err(|_| unreachable())?;
    Ok(request)
}

/// The status and body of an answered request.
fn answered(request: &XmlHttpRequest) -> (u16, String) {
    (
        request.status().unwrap_or_default(),
        request.response_text().ok().flatten().unwrap_or_default(),
    )
}

#[derive(Deserialize)]
struct WireError {
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    text: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Envelope<T> {
    Error { error: WireError },
    Ok { ok: T },
}

fn read<T: DeserializeOwned>((status, text): (u16, String)) -> Result<T> {
    match status {
        200 => {}
        // The session ended: load the sign-in page again.
        401 => {
            if let Some(window) = web_sys::window() {
                let _ = window.location().reload();
            }
            return Err(unreachable());
        }
        _ => return Err(unreachable()),
    }
    // Single-pass decode without materializing an intermediate `serde_json::Value`.
    match serde_json::from_str::<Envelope<T>>(&text).map_err(|_| unreachable())? {
        Envelope::Error { error } => Err(refusal(
            error.code.as_deref().unwrap_or("PF0000"),
            error.text.as_deref().unwrap_or_default(),
        )),
        Envelope::Ok { ok } => Ok(ok),
    }
}

/// Boxed async bridge for `proxyfilter_engine::answer_async_with`.
pub(crate) fn call_async_value(
    method: &str,
    params: Value,
) -> Pin<Box<dyn Future<Output = Result<Value>> + Send>> {
    Box::pin(later(method, params))
}

/// Ask for `method`. A refusal comes back with the server's code and words.
pub(crate) fn call<T: DeserializeOwned>(method: &str, params: Value) -> Result<T> {
    read(answered(&begin(method, &params, true)?))
}

/// Like [`call`], for answers that may take a while: the page keeps drawing
/// and `after` runs when the answer is in.
pub(crate) fn then<T: DeserializeOwned>(
    method: &str,
    params: Value,
    after: impl FnOnce(Result<T>) + 'static,
) {
    match begin(method, &params, false) {
        Ok(request) => {
            let finished = request.clone();
            let handler = Closure::once_into_js(move || after(read(answered(&finished))));
            request.set_onloadend(Some(handler.unchecked_ref()));
        }
        Err(error) => after(Err(error)),
    }
}

/// [`then`] as a future.
pub(crate) fn later<T: DeserializeOwned + Send + 'static>(
    method: &str,
    params: Value,
) -> impl Future<Output = Result<T>> + Send + 'static {
    let (done, answer) = tokio::sync::oneshot::channel();
    then(method, params, move |result| {
        let _ = done.send(result);
    });
    async move { answer.await.map_err(|_| unreachable())? }
}

/// Ask for `method` where the desktop code has no way to report a failure.
pub(crate) fn get<T: DeserializeOwned + Default>(method: &str, params: Value) -> T {
    call(method, params).unwrap_or_default()
}
