//! VPN nodes: the protocol runs inside the app, with a TCP/IP stack of its own
//! on the link, so the system's adapters, routes and DNS are left alone.

mod carrier;
mod l2tp;
mod mschap;
mod ppp;
#[cfg(test)]
mod server_tests;
mod session;

pub(crate) use carrier::Carrier;
pub(crate) use l2tp::PORT as L2TP_PORT;
pub(crate) use session::{Session, VpnStream, VpnUdp};
