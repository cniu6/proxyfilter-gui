//! IPsec for L2TP: IKEv1 with a pre-shared key, and ESP in UDP.

mod crypto;
mod esp;
mod ike;

pub(super) use esp::EspSa;
pub(super) use ike::{establish, IkeSa};

pub(super) const IKE_PORT: u16 = 500;
/// Four zero bytes tell IKE from ESP on the NAT port.
pub(super) const MARKER: [u8; 4] = [0; 4];
