//! Pure logic for the connection pickers: shared types, the 「用作条件」
//! term mapping and small helpers. Row extraction lives in `recent`/`system`;
//! nothing here touches GPUI or the network, so every rule is testable.
use crate::i18n::rules::pickers as tr;
mod recent;
mod system;
#[cfg(test)]
mod tests;

pub(in crate::ui::views::rules) use recent::{recent_rows, RecentRow};
pub(in crate::ui::views::rules) use system::{sys_view, SysRow, SYS_ROW_LIMIT};

use super::super::picker::usable_name;
use crate::ui::rule_draft::{PlaceChoice, RuleSeed};
use proxyfilter_core::{RuleAction, TransportProtocol};
use std::net::IpAddr;

/// Which snapshot a picked row came from; identity survives re-renders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui::views::rules) enum PickedKey {
    Recent(u64),
    System(usize),
}

/// Everything 「用作条件」 and 「用它新建规则」 need, captured at click time
/// so a later snapshot refresh cannot silently retarget the choice.
#[derive(Debug, Clone)]
pub(in crate::ui::views::rules) struct PickedConn {
    pub key: PickedKey,
    /// `apps` field term: literal executable basename, never a path.
    pub app_term: Option<String>,
    /// `hosts` field term: domain when recorded, else the IP text.
    pub host_term: Option<String>,
    pub port_term: Option<u16>,
    pub protocol: TransportProtocol,
    /// Draft name suggestion, already length-capped.
    pub seed_name: String,
}

impl PickedConn {
    /// At least one condition term exists; empty rows stay unpickable.
    pub fn has_terms(&self) -> bool {
        self.app_term.is_some() || self.host_term.is_some() || self.port_term.is_some()
    }

    /// The checked conditions become appendable field terms. `protocol`
    /// only narrows for plain TCP/UDP picks; Quic/Icmp/Any stay `None`.
    pub fn additions(&self, cond: &CondFlags) -> ConnTerms {
        let mut terms = ConnTerms::default();
        if cond.app {
            terms.apps.extend(self.app_term.clone());
        }
        if cond.target {
            terms.hosts.extend(self.host_term.clone());
        }
        if cond.port {
            terms
                .ports
                .extend(self.port_term.map(|port| port.to_string()));
        }
        if cond.protocol {
            terms.protocol = narrow_protocol(self.protocol);
        }
        terms
    }

    /// Prefill for 【用它新建规则】: a Block draft with the row's conditions.
    /// The protocol narrows only for plain TCP/UDP, matching `additions`.
    pub fn seed(&self) -> RuleSeed {
        RuleSeed {
            name: self.seed_name.clone(),
            apps: self.app_term.clone().unwrap_or_default(),
            hosts: self.host_term.clone().unwrap_or_default(),
            ports: self
                .port_term
                .map(|port| port.to_string())
                .unwrap_or_default(),
            protocol: narrow_protocol(self.protocol).unwrap_or(TransportProtocol::Any),
            action: RuleAction::Block,
            place: PlaceChoice::Top,
        }
    }
}

/// 「用作条件」 checkbox state; app+target+port default on, protocol off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui::views::rules) struct CondFlags {
    pub app: bool,
    pub target: bool,
    pub port: bool,
    pub protocol: bool,
}

impl CondFlags {
    pub fn new() -> Self {
        Self {
            app: true,
            target: true,
            port: true,
            protocol: false,
        }
    }
}

impl Default for CondFlags {
    fn default() -> Self {
        Self::new()
    }
}

/// Appended field terms plus an optional protocol narrowing.
#[derive(Debug, Default)]
pub(in crate::ui::views::rules) struct ConnTerms {
    pub apps: Vec<String>,
    pub hosts: Vec<String>,
    pub ports: Vec<String>,
    pub protocol: Option<TransportProtocol>,
}

pub(super) fn narrow_protocol(protocol: TransportProtocol) -> Option<TransportProtocol> {
    match protocol {
        TransportProtocol::Tcp | TransportProtocol::Udp => Some(protocol),
        _ => None,
    }
}

/// A usable `apps` term: nonzero PID and a literal basename, never a path.
pub(super) fn app_term(pid: u32, name: &str) -> Option<String> {
    let name = name.trim();
    if pid == 0 || name.is_empty() || name == tr::unknown_process() || !usable_name(name) {
        return None;
    }
    Some(name.to_owned())
}

/// The `hosts` term: prefer the recorded hostname when it is not an IP,
/// otherwise the resolved address text.
pub(super) fn host_term(host: &str, ip: Option<IpAddr>) -> Option<String> {
    let host = host.trim();
    if !host.is_empty() && host.parse::<IpAddr>().is_err() {
        return Some(host.to_owned());
    }
    ip.map(|addr| addr.to_string())
}

/// Rule names stay readable in lists; picker suggestions stay well below
/// the core's own limit.
pub(super) fn cap_name(name: String) -> String {
    const LIMIT: usize = 80;
    if name.chars().count() <= LIMIT {
        name
    } else {
        let mut capped: String = name.chars().take(LIMIT - 1).collect();
        capped.push('…');
        capped
    }
}
