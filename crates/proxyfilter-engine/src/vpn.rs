//! VPN nodes: the protocol runs inside the app, with a TCP/IP stack of its own
//! on the link, so the system's adapters, routes and DNS are left alone.

mod carrier;
mod ipsec;
mod l2tp;
mod mppe;
mod mschap;
mod node;
mod ppp;
mod pptp;
mod resolve;
#[cfg(test)]
mod server_tests;
mod session;

pub use node::{disconnect_all, hang_up_all};
pub(crate) use node::{Egress, Link, VpnRelay};
