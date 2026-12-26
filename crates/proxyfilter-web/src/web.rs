//! The console's own settings card, answered by the server.

#[path = "../../proxyfilter/src/web/types.rs"]
mod types;
pub(crate) use types::{WebError, WebStatus};
pub(crate) mod settings {
    pub(crate) use super::types::{Invalid, WebSettings};
}
