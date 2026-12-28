//! The DLL the process injection engine loads into the programs named in the
//! user's rules. It hooks Winsock's three ways of opening a TCP connection,
//! tells ProxyFilterGUI where each one wanted to go, and points it at the
//! engine's loopback relay. It changes nothing else in the program and does not
//! try to hide: it is an ordinary DLL in the module list.
//!
//! Empty on other systems, so the workspace builds everywhere.

pub mod protocol;

#[cfg(windows)]
mod windows;
