//! What the main port and the independent ports have in common: the client
//! protocols a port accepts and the account clients sign in with. A listener is
//! named by its port id, or `None` for the main one.

use super::{AppConfig, PortAuth};
use serde::{Deserialize, Serialize};

/// Which client protocols a port accepts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PortProtocol {
    /// HTTP and SOCKS on one port, told apart by the first byte.
    #[default]
    Mixed,
    /// Plain HTTP and CONNECT only.
    Http,
    /// SOCKS4, SOCKS4a and SOCKS5 only.
    Socks,
}

impl PortProtocol {
    pub const ALL: [Self; 3] = [Self::Mixed, Self::Http, Self::Socks];

    pub fn is_mixed(&self) -> bool {
        *self == Self::Mixed
    }

    /// The system proxy and the exit address check speak HTTP.
    pub fn accepts_http(self) -> bool {
        self != Self::Socks
    }

    pub fn accepts_socks(self) -> bool {
        self != Self::Http
    }
}

impl AppConfig {
    pub fn listener_auth(&self, id: Option<&str>) -> Option<&PortAuth> {
        match id {
            None => self.mixed_auth.as_ref(),
            Some(id) => self.proxy_ports.iter().find(|p| p.id == id)?.auth.as_ref(),
        }
    }

    pub fn listener_protocol(&self, id: Option<&str>) -> PortProtocol {
        match id {
            None => self.mixed_protocol,
            Some(id) => self
                .proxy_ports
                .iter()
                .find(|p| p.id == id)
                .map(|p| p.protocol)
                .unwrap_or_default(),
        }
    }

    pub fn set_listener_protocol(&mut self, id: Option<&str>, protocol: PortProtocol) {
        match id {
            None => self.mixed_protocol = protocol,
            Some(id) => {
                if let Some(port) = self.proxy_ports.iter_mut().find(|p| p.id == id) {
                    port.protocol = protocol;
                }
            }
        }
    }

    /// Each account in use once, with the listeners that sign in with it, the
    /// main port first.
    pub fn accounts(&self) -> Vec<(PortAuth, Vec<Option<String>>)> {
        let mut accounts: Vec<(PortAuth, Vec<Option<String>>)> = Vec::new();
        let listeners = std::iter::once((None, self.mixed_auth.as_ref())).chain(
            self.proxy_ports
                .iter()
                .map(|p| (Some(p.id.clone()), p.auth.as_ref())),
        );
        for (id, auth) in listeners {
            let Some(auth) = auth else { continue };
            match accounts.iter_mut().find(|(known, _)| known == auth) {
                Some((_, users)) => users.push(id),
                None => accounts.push((auth.clone(), vec![id])),
            }
        }
        accounts
    }

    /// The other listeners that sign in with the same account as `id`.
    pub fn sharing_account(&self, id: Option<&str>) -> Vec<Option<String>> {
        let Some(auth) = self.listener_auth(id) else {
            return Vec::new();
        };
        self.accounts()
            .into_iter()
            .find(|(known, _)| known == auth)
            .map(|(_, users)| users)
            .unwrap_or_default()
            .into_iter()
            .filter(|user| user.as_deref() != id)
            .collect()
    }

    /// Set or remove the account of one listener. With `everyone`, a new
    /// account also replaces the old one wherever else it is used.
    pub fn set_listener_auth(&mut self, id: Option<&str>, auth: Option<PortAuth>, everyone: bool) {
        let mut targets = vec![id.map(str::to_owned)];
        if everyone && auth.is_some() {
            targets.extend(self.sharing_account(id));
        }
        for target in targets {
            match target {
                None => self.mixed_auth = auth.clone(),
                Some(id) => {
                    if let Some(port) = self.proxy_ports.iter_mut().find(|p| p.id == id) {
                        port.auth = auth.clone();
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProxyPort;

    fn account() -> PortAuth {
        PortAuth {
            username: "me".into(),
            password: crate::made_up(),
        }
    }

    /// The first account on the shared port and on "a", the second on "b".
    fn config_with(one: &PortAuth, two: &PortAuth) -> AppConfig {
        let port = |id: &str, auth| ProxyPort {
            id: id.into(),
            name: id.into(),
            auth,
            ..Default::default()
        };
        AppConfig {
            mixed_auth: Some(one.clone()),
            proxy_ports: vec![
                port("a", Some(one.clone())),
                port("b", Some(two.clone())),
                port("c", None),
            ],
            ..Default::default()
        }
    }

    fn config() -> AppConfig {
        config_with(&account(), &account())
    }

    #[test]
    fn a_shared_account_is_listed_once_and_changes_everywhere_on_request() {
        let (one, two, new, own) = (account(), account(), account(), account());
        let mut cfg = config_with(&one, &two);
        let users: Vec<_> = cfg.accounts().into_iter().map(|(_, u)| u).collect();
        assert_eq!(
            users,
            [vec![None, Some("a".into())], vec![Some("b".into())]]
        );
        assert_eq!(cfg.sharing_account(Some("a")), [None]);

        cfg.set_listener_auth(Some("a"), Some(new.clone()), true);
        assert_eq!(cfg.mixed_auth, Some(new.clone()));
        assert_eq!(cfg.listener_auth(Some("b")), Some(&two));

        cfg.set_listener_auth(Some("a"), Some(own.clone()), false);
        assert_eq!(cfg.mixed_auth, Some(new.clone()));

        // Removing a password never reaches past the one listener.
        cfg.set_listener_auth(None, None, true);
        assert_eq!(cfg.mixed_auth, None);
        assert_eq!(cfg.listener_auth(Some("a")), Some(&own));
    }

    #[test]
    fn the_protocol_is_only_written_when_it_is_not_mixed() {
        let mut cfg = config();
        assert!(!toml::to_string(&cfg)
            .unwrap()
            .contains("protocol = \"Mixed\""));
        cfg.set_listener_protocol(None, PortProtocol::Socks);
        cfg.set_listener_protocol(Some("b"), PortProtocol::Http);
        let text = toml::to_string(&cfg).unwrap();
        let back: AppConfig = toml::from_str(&text).unwrap();
        assert_eq!(back.listener_protocol(None), PortProtocol::Socks);
        assert_eq!(back.listener_protocol(Some("b")), PortProtocol::Http);
        assert_eq!(back.listener_protocol(Some("c")), PortProtocol::Mixed);
    }
}
