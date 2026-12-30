//! Explicit HTTPS lookups. Server addresses belong to TCP probes; the exit
//! address here is observed through a separate, interface-bound proxy tunnel,
//! through one node or through every hop of a chain.
mod book;
mod cache;
mod core_impl;
mod model;
mod node;
mod places;
mod providers;
#[cfg(test)]
mod tests;

pub(crate) use model::IpCache;
pub(crate) use model::{
    short_name, Attribution, Carrier, CountryCode, Lookup, LookupState, NodeIps, OwnIps, Place,
};
// Internal types shared between submodules through `use super::*`.
use book::{path_print, Book};
use model::{
    path, route_to, Cached, CachedExit, Endpoint, Job, ManualState, NodeSlot, Path, ProviderState,
};
use node::exit_through;
pub(crate) use providers::local_place;
#[cfg(test)]
use providers::GeoPayload;
use providers::{fetch_echo, is_local, lookup_attribution};

use super::{notices, UnifiedCore};
use crate::{i18n::ip_info as tr, problem::Problem};
use anyhow::{ensure, Result};
use parking_lot::Mutex;
use proxyfilter_core::{
    preview_chain_route, AppConfig, MemoryLogRing, ProxyNode, ProxyProtocol, UpstreamRoute,
};
use serde::Deserialize;
use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::runtime::Handle;
use tokio::task::AbortHandle;
use tokio::time::timeout;

/// Hard upper bound for a single lookup, including DNS and connect.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);
/// A failed or rate-limited provider is skipped for this long.
const PROVIDER_COOLDOWN: Duration = Duration::from_secs(60);
/// Maximum concurrent node exit lookups; the rest wait in a FIFO.
const MAX_CONCURRENT_NODE_LOOKUPS: usize = 4;
/// The cache slot for hops under test in the chain editor. No node or chain id
/// can be this: it is never written to a profile.
#[cfg(feature = "desktop")]
const DRAFT_EXIT: &str = "chain-draft";
/// Keep result and input memory bounded in long sessions.
const MAX_INPUT: usize = 128;
const MAX_BODY: usize = 64 * 1024;
const MAX_CACHED_NODES: usize = 256;

/// Retryable third-party services. Keys are fixed names, never user input.
const GEO_PROVIDERS: [(&str, &str); 2] = [
    ("ipapi.co", "https://ipapi.co/{ip}/json/"),
    ("ipwho.is", "https://ipwho.is/{ip}"),
];
/// Family-specific plain-text echoes. The host names themselves select the
/// address family at the remote side, which also works through a SOCKS5h proxy.
const ECHO_V4: [&str; 2] = ["https://api.ipify.org", "https://ipv4.icanhazip.com"];
const ECHO_V6: [&str; 2] = ["https://api6.ipify.org", "https://ipv6.icanhazip.com"];
