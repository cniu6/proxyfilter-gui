//! Process injection, as proxychains and Proxifier do it: a small DLL
//! (`proxyfilter-hook`) is loaded into the programs that the user's rules name,
//! and points their TCP connects at a loopback relay of ours. No driver and no
//! administrator are needed, only the right to open the program, and nothing is
//! hidden from security software.
//!
//! What it does not cover: UDP (including QUIC and DNS lookups), programs no
//! rule names, connections opened before the DLL was in, packaged
//! (AppContainer) programs, and programs that bypass Winsock. An elevated
//! program can only be opened by an elevated engine.

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod pe;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod targets;

/// The wire format of the DLL, compiled from the same file.
// The engine only reads requests and writes redirects.
#[allow(dead_code)]
#[path = "../../../../proxyfilter-hook/src/protocol.rs"]
mod protocol;

#[cfg(windows)]
mod injector;
#[cfg(windows)]
pub(crate) mod library;
#[cfg(windows)]
mod pipe;
#[cfg(windows)]
mod running;
#[cfg(windows)]
mod watcher;

#[cfg(windows)]
pub(crate) use running::start;
