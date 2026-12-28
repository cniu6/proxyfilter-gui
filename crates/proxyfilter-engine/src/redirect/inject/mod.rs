//! Process injection, as proxychains and Proxifier do it: a small library
//! (`proxyfilter-hook`) inside a program points its TCP connects at a loopback
//! relay of ours. No driver and no administrator are needed, and nothing is
//! hidden from security software.
//!
//! On Windows the engine loads the DLL into the programs that the user's rules
//! name. On Linux the programs started with `proxyfilter run` preload it
//! (`LD_PRELOAD`), and so do their children.
//!
//! What it does not cover: UDP (including QUIC and DNS lookups), and programs
//! that bypass the C library or Winsock. On Windows also: programs no rule
//! names, connections opened before the DLL was in, and packaged
//! (AppContainer) programs; an elevated program can only be opened by an
//! elevated engine. On Linux also: statically linked and set-user-ID programs.

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod pe;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod targets;

/// The wire format of the library, compiled from the same file.
// The engine only reads requests and writes redirects.
#[allow(dead_code)]
#[path = "../../../../proxyfilter-hook/src/protocol.rs"]
mod protocol;
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
mod table;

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

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub(crate) mod preload;
#[cfg(target_os = "linux")]
pub(crate) use linux::start;
