//! The library the process injection engine loads into programs: a DLL on
//! Windows, put into the programs the user's rules name, and a shared object on
//! Linux, preloaded into the programs started with `proxyfilter run`. It hooks
//! the calls that open a TCP connection, tells ProxyFilterGUI where each one
//! wanted to go, and points it at the engine's loopback relay. It changes
//! nothing else in the program and does not try to hide.
//!
//! Empty on other systems, so the workspace builds everywhere.

pub mod protocol;

#[cfg(all(target_os = "linux", not(test)))]
mod linux;
#[cfg(windows)]
mod windows;
