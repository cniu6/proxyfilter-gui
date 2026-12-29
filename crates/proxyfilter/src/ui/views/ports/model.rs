//! Window-local state: drafts, selections, confirmations and adapter snapshots.
//! Committed values always come from `AppConfig` under the config lock.
use super::account::PortDialog;
use super::auth::AuthDraft;
use super::listens::{self, Listen};
use super::validate::{self, Invalid};
use crate::i18n::ports as tr;
use crate::ui::fields::Field;
use gpui_kit::*;
use proxyfilter_core::{
    AppConfig, NetworkInterfaceInfo, PortListen, PortProtocol, ProxyPort, DEFAULT_PORT, PORT_RANGE,
};
use std::collections::BTreeSet;

/// Typed routing choice; avoids magic strings in menu items.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum RouteChoice {
    FollowRules,
    Direct,
    Proxy(String),
}

impl RouteChoice {
    pub(in crate::ui) fn from_port(port: &ProxyPort) -> Self {
        if port.follow_rules {
            Self::FollowRules
        } else if let Some(id) = port.proxy_id.clone() {
            Self::Proxy(id)
        } else {
            Self::Direct
        }
    }

    pub(in crate::ui) fn apply_to(&self, port: &mut ProxyPort) {
        match self {
            Self::FollowRules => {
                port.follow_rules = true;
                port.proxy_id = None;
            }
            Self::Direct => {
                port.follow_rules = false;
                port.proxy_id = None;
            }
            Self::Proxy(id) => {
                port.follow_rules = false;
                port.proxy_id = Some(id.clone());
            }
        }
    }
}

/// Confirmation bound to the exact source list and revision that opened it.
#[derive(Clone, PartialEq, Eq)]
pub(in crate::ui) enum Pending {
    Delete {
        ids: BTreeSet<String>,
        revision: u64,
    },
    Stop {
        ids: BTreeSet<String>,
        revision: u64,
    },
    Start {
        ids: BTreeSet<String>,
        revision: u64,
    },
    Review {
        revision: u64,
        creating: bool,
        candidate: Box<ProxyPort>,
        old_sources: Option<String>,
    },
}

impl Pending {
    /// A confirmation is valid only if the source list and revision still match.
    pub(in crate::ui) fn matches(&self, cfg: &AppConfig, current_revision: u64) -> bool {
        let expected = match self {
            Self::Delete { revision, .. }
            | Self::Stop { revision, .. }
            | Self::Start { revision, .. }
            | Self::Review { revision, .. } => *revision,
        };
        if expected != current_revision {
            return false;
        }
        let live: BTreeSet<String> = cfg.proxy_ports.iter().map(|p| p.id.clone()).collect();
        match self {
            Self::Delete { ids, .. } | Self::Stop { ids, .. } | Self::Start { ids, .. } => {
                ids.iter().all(|id| live.contains(id))
            }
            Self::Review {
                candidate,
                creating,
                ..
            } => live.contains(&candidate.id) != *creating,
        }
    }
}

/// Suggest an unused configured address, keeping the given IP. The app's own
/// port range stays inside itself while it has room; another port counts up.
/// Actual OS reservation happens only on activation.
pub(super) fn suggest_address(cfg: &AppConfig, initial: &str) -> String {
    let Ok(mut addr) = initial.parse::<std::net::SocketAddr>() else {
        return initial.to_owned();
    };
    let primary = cfg
        .mixed_listen_addr
        .replacen("localhost:", "127.0.0.1:", 1)
        .parse::<std::net::SocketAddr>()
        .ok();
    let main_port_used = cfg.active_engine == proxyfilter_core::EngineMode::MixedInbound
        || cfg
            .companions()
            .contains(&proxyfilter_core::EngineMode::MixedInbound);
    let in_use = |addr| {
        (main_port_used && Some(addr) == primary)
            || cfg
                .proxy_ports
                .iter()
                .any(|port| port.addresses().contains(&addr))
    };
    if !in_use(addr) {
        return addr.to_string();
    }
    let start = addr.port();
    let range = PORT_RANGE.contains(&start).then_some(PORT_RANGE);
    let free = range
        .into_iter()
        .flatten()
        .chain((start..=u16::MAX).skip(1))
        .find(|&port| {
            addr.set_port(port);
            !in_use(addr)
        });
    addr.set_port(free.unwrap_or(DEFAULT_PORT));
    addr.to_string()
}

/// One port in flight. GPUI inputs own text; ids come from committed entries.
pub(in crate::ui) struct Draft {
    pub editing_id: Option<String>,
    pub original: ProxyPort,
    name: Field,
    listen: Field,
    clients: Field,
    pub listen_nic_id: Option<String>,
    pub more_listen: Vec<PortListen>,
    pub route: RouteChoice,
    pub route_scroll: UniformListScrollHandle,
    pub outbound_nic_id: Option<String>,
    pub enabled: bool,
    pub auth: Option<AuthDraft>,
    pub protocol: PortProtocol,
    pub error: Option<Invalid>,
    pub revision: u64,
}

impl Draft {
    pub(in crate::ui) fn new(
        source: Option<&ProxyPort>,
        revision: u64,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let base = source.cloned().unwrap_or_else(|| ProxyPort {
            id: crate::ui::fields::fresh_id("port"),
            ..ProxyPort::default()
        });
        let route = RouteChoice::from_port(&base);
        Self {
            editing_id: source.map(|p| p.id.clone()),
            name: Field::new(base.name.clone(), tr::name_placeholder, window, cx),
            listen: Field::new_no_space(
                base.listen_addr.clone(),
                tr::listen_placeholder,
                window,
                cx,
            ),
            clients: Field::new(
                base.allowed_clients.join(", "),
                tr::clients_placeholder,
                window,
                cx,
            ),
            listen_nic_id: base.listen_nic_id.clone(),
            more_listen: base.more_listen.clone(),
            route,
            route_scroll: UniformListScrollHandle::new(),
            outbound_nic_id: base.outbound_nic_id.clone(),
            enabled: base.enabled,
            auth: base
                .auth
                .as_ref()
                .map(|auth| AuthDraft::new(Some(auth), window, cx)),
            protocol: base.protocol,
            error: None,
            revision,
            original: base,
        }
    }

    pub(in crate::ui) fn name_field(&self) -> &Field {
        &self.name
    }
    pub(in crate::ui) fn listen_field(&self) -> &Field {
        &self.listen
    }
    pub(in crate::ui) fn clients_field(&self) -> &Field {
        &self.clients
    }

    /// Every address the draft listens on, the typed one first.
    pub(super) fn listens(&self, cx: &App) -> Vec<Listen> {
        let text = self.listen.text(cx);
        listens::of(&text, self.listen_nic_id.as_deref(), &self.more_listen)
    }

    /// Store the chosen addresses: the first fills the text field and keeps the
    /// port number, the rest follow it.
    pub(super) fn set_listens(&mut self, chosen: Vec<Listen>, window: &mut Window, cx: &mut App) {
        let current_port = validate::parse_listen(&self.listen.text(cx))
            .map(|(_, p)| p)
            .unwrap_or(DEFAULT_PORT);
        let mut chosen = chosen.into_iter();
        let Some((ip, nic_id)) = chosen.next() else {
            return;
        };
        self.listen.set_text(
            std::net::SocketAddr::new(ip, current_port).to_string(),
            window,
            cx,
        );
        self.listen_nic_id = nic_id;
        self.more_listen = chosen
            .map(|(addr, nic_id)| PortListen { addr, nic_id })
            .collect();
        if !self.reaches_network() {
            self.clients.set_text("", window, cx);
        }
    }

    /// Whether any chosen address belongs to an adapter.
    pub(super) fn reaches_network(&self) -> bool {
        self.listen_nic_id.is_some() || self.more_listen.iter().any(|m| m.nic_id.is_some())
    }

    /// Read inputs into a candidate; stable id is never taken from user text.
    pub(in crate::ui) fn value(&self, cx: &App) -> ProxyPort {
        let clients = validate::split_clients(&self.clients.text(cx));
        let mut port = ProxyPort {
            id: self.original.id.clone(),
            name: self.name.text(cx),
            enabled: self.enabled,
            listen_addr: self.listen.text(cx),
            listen_nic_id: self.listen_nic_id.clone(),
            more_listen: self.more_listen.clone(),
            allowed_clients: clients,
            follow_rules: true,
            proxy_id: None,
            outbound_nic_id: self.outbound_nic_id.clone(),
            auth: self.auth.as_ref().map(|auth| auth.value(cx)),
            protocol: self.protocol,
        };
        self.route.apply_to(&mut port);
        port
    }

    /// Validate against the committed snapshot; returns normalized clients.
    pub(in crate::ui) fn check(
        &mut self,
        cfg: &AppConfig,
        nics: &[NetworkInterfaceInfo],
        cx: &App,
    ) -> Option<Vec<String>> {
        let value = self.value(cx);
        match validate::validate(&value, cfg, nics, self.editing_id.as_deref()) {
            Ok(clients) => {
                self.error = None;
                Some(clients)
            }
            Err(err) => {
                self.error = Some(err);
                None
            }
        }
    }

    /// Language switch refreshes placeholders without touching typed text.
    pub(in crate::ui) fn refresh(&self, window: &mut Window, cx: &mut App) {
        self.name.refresh(window, cx);
        self.listen.refresh(window, cx);
        self.clients.refresh(window, cx);
        if let Some(auth) = &self.auth {
            auth.refresh(window, cx);
        }
    }
}

/// Embedded in `ProxyFilterApp` by the coordinator.
#[derive(Default)]
pub struct State {
    pub(in crate::ui) draft: Option<Draft>,
    pub(in crate::ui) selected: BTreeSet<String>,
    pub(in crate::ui) pending: Option<Pending>,
    pub(in crate::ui) error: Option<Invalid>,
    pub(in crate::ui) nics: Option<Vec<NetworkInterfaceInfo>>,
    pub(in crate::ui) refreshing: bool,
    pub(in crate::ui) nic_epoch: u64,
    /// The account or main address dialog over the list.
    pub(in crate::ui) dialog: Option<PortDialog>,
    /// Inline draft for creating/editing a port-forwarding rule.
    pub(in crate::ui) forward_draft: Option<super::forwards::ForwardDraft>,
    /// Pending confirmation for deleting, enabling, or reconfiguring a port forward.
    pub(in crate::ui) forward_confirm: Option<super::forwards::ForwardConfirm>,
}

impl State {
    pub(in crate::ui) fn refresh(&self, window: &mut Window, cx: &mut App) {
        if let Some(draft) = &self.draft {
            draft.refresh(window, cx);
        }
        if let Some(fwd) = &self.forward_draft {
            fwd.refresh(window, cx);
        }
        match &self.dialog {
            Some(PortDialog::Account(account)) => {
                if let Some(auth) = &account.auth {
                    auth.refresh(window, cx);
                }
            }
            Some(PortDialog::MainAddress(main)) => main.field.refresh(window, cx),
            None => {}
        }
    }

    pub(in crate::ui) fn editing(&self) -> bool {
        self.draft.is_some() || self.forward_draft.is_some()
    }

    /// Leaving clears confirmations and selection, and invalidates pending NIC enumeration.
    pub(in crate::ui) fn leave(&mut self) {
        self.pending = None;
        self.dialog = None;
        self.forward_confirm = None;
        self.selected.clear();
        self.nic_epoch = self.nic_epoch.wrapping_add(1);
        self.refreshing = false;
    }
}

/// Request adapter enumeration off the UI thread; results are epoch-checked.
pub(in crate::ui) fn spawn_nic_refresh(
    state: &mut State,
    _window: &mut Window,
    cx: &mut Context<crate::ui::ProxyFilterApp>,
) {
    if state.refreshing {
        return;
    }
    state.refreshing = true;
    state.nics = None;
    state.nic_epoch = state.nic_epoch.wrapping_add(1);
    let epoch = state.nic_epoch;
    #[cfg(target_arch = "wasm32")]
    {
        cx.spawn(async move |weak, cx| {
            let result = proxyfilter_engine::try_list_system_interfaces_async().await;
            let _ = weak.update(cx, |app, cx| {
                let ports = &mut app.ports;
                if ports.nic_epoch != epoch {
                    return;
                }
                ports.refreshing = false;
                ports.nics = Some(result.unwrap_or_default());
                cx.notify();
            });
        })
        .detach();
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let task = cx
            .background_executor()
            .spawn(async { proxyfilter_engine::try_list_system_interfaces() });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |app, cx| {
                let ports = &mut app.ports;
                if ports.nic_epoch != epoch {
                    return;
                }
                ports.refreshing = false;
                ports.nics = Some(result.unwrap_or_default());
                cx.notify();
            });
        })
        .detach();
    }
}

/// True when the address reaches beyond loopback.
pub(in crate::ui) fn needs_nonloopback_confirmation(port: &ProxyPort) -> bool {
    port.addresses().iter().any(|a| !a.ip().is_loopback())
}

#[cfg(test)]
mod tests;
