//! What the desktop gets from its runtime: something to await and to stop.

use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};

/// An answer on its way from the server.
pub(crate) struct Task<T> {
    answer: Pin<Box<dyn Future<Output = T> + Send>>,
    /// Set once work that reports its progress has ended.
    done: Option<Arc<AtomicBool>>,
    cancel: Cancel,
}

impl<T> Task<T> {
    pub(crate) fn new(answer: impl Future<Output = T> + Send + 'static) -> Self {
        Self {
            answer: Box::pin(answer),
            done: None,
            cancel: Cancel(None),
        }
    }

    /// Work the server does on its own: `done` says when to stop watching it,
    /// and `stopped` that it was called off.
    pub(crate) fn running(
        answer: impl Future<Output = T> + Send + 'static,
        done: Arc<AtomicBool>,
        stopped: Arc<AtomicBool>,
    ) -> Self {
        Self {
            done: Some(done),
            cancel: Cancel(Some(stopped)),
            ..Self::new(answer)
        }
    }

    pub(crate) fn abort_handle(&self) -> Cancel {
        Cancel(self.cancel.0.clone())
    }

    pub(crate) fn abort(&self) {
        self.cancel.abort();
    }

    pub(crate) fn is_finished(&self) -> bool {
        self.done
            .as_ref()
            .is_none_or(|done| done.load(Ordering::Acquire))
    }
}

impl<T> Future for Task<T> {
    type Output = Result<T, Infallible>;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        self.answer.as_mut().poll(context).map(Ok)
    }
}

/// Calls off a download; other calls are over too soon to need it.
pub(crate) struct Cancel(Option<Arc<AtomicBool>>);

impl Cancel {
    pub(crate) fn abort(&self) {
        if let Some(stopped) = &self.0 {
            if !stopped.swap(true, Ordering::AcqRel) {
                crate::remote::then::<()>("cancel_download", serde_json::Value::Null, |_| {});
            }
        }
    }
}
