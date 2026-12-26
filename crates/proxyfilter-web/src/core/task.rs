//! What the desktop gets from its runtime: something to await and to stop.

use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

/// An answer on its way from the server.
pub(crate) struct Task<T>(Pin<Box<dyn Future<Output = T> + Send>>);

impl<T> Task<T> {
    pub(crate) fn new(answer: impl Future<Output = T> + Send + 'static) -> Self {
        Self(Box::pin(answer))
    }

    pub(crate) fn abort_handle(&self) -> Cancel {
        Cancel
    }

    pub(crate) fn abort(&self) {}

    pub(crate) fn is_finished(&self) -> bool {
        true
    }
}

impl<T> Future for Task<T> {
    type Output = Result<T, Infallible>;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        self.0.as_mut().poll(context).map(Ok)
    }
}

/// The server is not asked to stop what it has started.
pub(crate) struct Cancel;

impl Cancel {
    pub(crate) fn abort(&self) {}
}
