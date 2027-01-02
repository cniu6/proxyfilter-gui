//! Client side of every upstream proxy protocol, as handshakes over a generic
//! byte stream so any hop can wrap the one before it (TLS to an HTTPS proxy,
//! Shadowsocks AEAD framing, SOCKS and HTTP tunnels).
//!
//! Nothing here opens a socket or consults routing policy: engines dial the
//! entry hop themselves (keeping their loop guards and NIC binding) and then
//! hand the connected [`UpstreamStream`] to [`crate::chain`].
//!
//! Credentials are only ever written to the wire. No error produced here
//! contains a user name, password, key or cipher text.

pub mod http;
pub mod shadowsocks;
pub mod socks4;
pub mod socks5;
mod stream;
pub mod tls;
pub mod tls_fragment;

#[cfg(test)]
mod tests;

pub use stream::{Io, UpstreamStream};

use proxyfilter_core::ProxyNode;

/// Proxy authentication taken from a [`ProxyNode`]. A missing password is the
/// empty string on the wire.
#[derive(Clone, Copy)]
pub struct Credentials<'a> {
    pub username: &'a str,
    pub password: &'a str,
}

impl std::fmt::Debug for Credentials<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials").finish_non_exhaustive()
    }
}

impl<'a> Credentials<'a> {
    /// Credentials for the node's SOCKS5 or HTTP login, when it has a user name.
    pub fn of(node: &'a ProxyNode) -> Option<Self> {
        node.username.as_deref().map(|username| Self {
            username,
            password: node.password.as_deref().unwrap_or(""),
        })
    }
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard padded Base64, for `Proxy-Authorization: Basic`.
/// The credential part of an HTTP `Basic` authorization header.
pub fn basic_token(username: &str, password: &str) -> String {
    base64(format!("{username}:{password}").as_bytes())
}

pub(crate) fn base64(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |acc, (i, b)| acc | u32::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(BASE64[(n >> (18 - 6 * i) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}
