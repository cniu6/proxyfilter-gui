//! The server checks for releases, and downloads and installs them on the
//! computer that runs the program. The page only watches.

use super::task::Task;
use crate::remote;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::oneshot;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::JsCast;

pub(crate) use super::shared::{Asset, Check, Fault, Kind, Release, UpdateRoute};
pub(crate) use super::task::Cancel;

/// The download itself stays on the server.
pub(crate) struct Download;

/// The server's check, with a failure named by its code.
pub(crate) type Checked = Result<(Check, UpdateRoute), Fault>;

type Downloaded = Result<(Download, UpdateRoute), Fault>;

pub(crate) fn fault(wire: &str) -> Fault {
    let (code, until) = match wire.split_once('@') {
        Some((code, until)) => (code, until.parse().ok()),
        None => (wire, None),
    };
    [
        Fault::Proxy,
        Fault::Network,
        Fault::RateLimit(until),
        Fault::Metadata,
        Fault::InvalidAsset,
        Fault::Storage,
        Fault::Elevated,
        Fault::Install,
    ]
    .into_iter()
    .find(|fault| fault.code() == code)
    .unwrap_or(Fault::Network)
}

#[derive(Deserialize)]
struct Status {
    done: u64,
    result: Option<Result<UpdateRoute, String>>,
}

struct Watch {
    count: Arc<AtomicU64>,
    ended: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
    answer: oneshot::Sender<Downloaded>,
}

impl Watch {
    fn end(self, result: Downloaded) {
        self.ended.store(true, Ordering::Release);
        let _ = self.answer.send(result);
    }

    /// Ask again shortly, until it ends or is called off.
    fn again(self) {
        let ask = Closure::once_into_js(move || {
            if self.stopped.load(Ordering::Acquire) {
                return;
            }
            remote::then::<Status>("download_status", Value::Null, move |status| {
                let Ok(status) = status else {
                    return self.end(Err(Fault::Network));
                };
                self.count.store(status.done, Ordering::Relaxed);
                match status.result {
                    None => self.again(),
                    Some(Ok(route)) => self.end(Ok((Download, route))),
                    Some(Err(code)) => self.end(Err(fault(&code))),
                }
            });
        });
        if let Some(window) = web_sys::window() {
            let _ = window
                .set_timeout_with_callback_and_timeout_and_arguments_0(ask.unchecked_ref(), 500);
        }
    }
}

/// Have the server download what its last check offered.
pub(crate) fn download(
    proxy: String,
    preferred: Option<UpdateRoute>,
    count: Arc<AtomicU64>,
) -> Task<Downloaded> {
    let (answer, finished) = oneshot::channel();
    let watch = Watch {
        count,
        ended: Arc::default(),
        stopped: Arc::default(),
        answer,
    };
    let (ended, stopped) = (watch.ended.clone(), watch.stopped.clone());
    match remote::call::<()>("download_release", json!([proxy, preferred])) {
        Ok(()) => watch.again(),
        Err(_) => watch.end(Err(Fault::Install)),
    }
    Task::running(
        async move { finished.await.unwrap_or(Err(Fault::Network)) },
        ended,
        stopped,
    )
}
