//! The local Mixed port's defaults and password, and which engines can run
//! next to the one that captures traffic.

use super::AppConfig;
use crate::{issue::Issue, EngineMode};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;

/// Port of the local Mixed listener on a new install.
pub const DEFAULT_PORT: u16 = 8765;
/// Ports suggested for further listeners, kept away from the usual 7890-style ones.
pub const PORT_RANGE: RangeInclusive<u16> = 8761..=8770;
/// The default main listener written by schema 5 and older.
const OLD_DEFAULT_LISTENER: &str = "127.0.0.1:17890";
const OLD_DEFAULT_TUN_MTU: u16 = 1500;

/// User name and password a client has to send to a Mixed port.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortAuth {
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for PortAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PortAuth(<redacted>)")
    }
}

impl PortAuth {
    /// SOCKS5 carries each field with a one-byte length and HTTP Basic splits
    /// at the first colon, so both limits apply to one shared password.
    pub fn validate(&self) -> Result<()> {
        let field =
            |text: &str| (1..=255).contains(&text.len()) && !text.chars().any(char::is_control);
        ensure!(
            field(&self.username) && field(&self.password) && !self.username.contains(':'),
            Issue::PortAuth
        );
        Ok(())
    }
}

impl EngineMode {
    /// Whether `extra` can run while `self` is the engine that takes traffic.
    ///
    /// Two engines that both capture (TUN, WinDivert, the redirect engines)
    /// would handle every connection twice, so only one of them runs. The
    /// Mixed port only serves clients that connect to it, so it can run next
    /// to another.
    pub fn can_stack(self, extra: Self) -> bool {
        match extra {
            Self::MixedInbound => self != Self::MixedInbound,
            _ => false,
        }
    }

    /// The modes that can ever be stacked on another one.
    pub const STACKABLE: [Self; 1] = [Self::MixedInbound];
}

pub(super) fn default_stack() -> Vec<EngineMode> {
    vec![EngineMode::MixedInbound]
}

impl AppConfig {
    /// Engines to run next to `active_engine`, in start order. A stacked choice
    /// that does not fit the current engine is kept in the file and skipped.
    pub fn companions(&self) -> Vec<EngineMode> {
        EngineMode::STACKABLE
            .into_iter()
            .filter(|mode| {
                self.stacked_engines.contains(mode)
                    && self.active_engine.can_stack(*mode)
                    && (*mode != EngineMode::MixedInbound || !self.port_serves_main_listener())
            })
            .collect()
    }

    /// Ports of [`PORT_RANGE`] the main listener may take while another
    /// program holds the default one, in the order to try them. A port the
    /// user set is never replaced, so anything else gives none.
    pub fn main_port_fallbacks(&self) -> Vec<u16> {
        if self.mixed_listen_addr != format!("127.0.0.1:{DEFAULT_PORT}") {
            return Vec::new();
        }
        // Leave alone what the file already gives to something else.
        let ports: Vec<u16> = self
            .proxy_ports
            .iter()
            .flat_map(|p| p.addresses())
            .map(|addr| addr.port())
            .chain(
                self.port_forwards
                    .iter()
                    .filter_map(|f| f.listen_addr.parse::<std::net::SocketAddr>().ok())
                    .map(|addr| addr.port()),
            )
            .chain(self.proxies.iter().map(|node| node.port))
            .chain(
                (self.dns_and_leak.server.listen_port != 0)
                    .then_some(self.dns_and_leak.server.listen_port),
            )
            .collect();
        (DEFAULT_PORT + 1..=*PORT_RANGE.end())
            .chain(*PORT_RANGE.start()..DEFAULT_PORT)
            .filter(|port| !ports.contains(port))
            .collect()
    }

    /// An enabled independent port already listens where the Mixed port would.
    pub fn port_serves_main_listener(&self) -> bool {
        let Ok(main) = self.listener() else {
            return false;
        };
        self.proxy_ports
            .iter()
            .any(|p| p.enabled && p.addresses().contains(&main))
    }

    /// Turn a stacked mode on or off.
    pub fn set_stacked(&mut self, mode: EngineMode, on: bool) {
        self.stacked_engines.retain(|m| *m != mode);
        if on {
            self.stacked_engines.push(mode);
        }
    }

    /// Move a file that still has the old default TUN MTU to the new one.
    /// Choosing 1500 again afterwards is kept.
    pub(super) fn adopt_default_mtu(&mut self) {
        if self.schema_version < 7 && self.tun_mtu == OLD_DEFAULT_TUN_MTU {
            self.tun_mtu = crate::tun_tuning::TUN_MTU_MAX;
        }
    }

    /// Move profiles saved before schema 8 off the old blocking defaults
    /// (`DropUdp443ToForceTcp` and `block_non_a_aaaa_dns_over_proxy = true`).
    /// Re-enabling either after schema 8 is kept untouched.
    pub(super) fn adopt_default_protection(&mut self) {
        if self.schema_version < 8 {
            if self.dns_and_leak.quic_policy == crate::QuicFallbackPolicy::DropUdp443ToForceTcp {
                self.dns_and_leak.quic_policy = crate::QuicFallbackPolicy::FollowRules;
            }
            if self.advanced_protection.block_non_a_aaaa_dns_over_proxy {
                self.advanced_protection.block_non_a_aaaa_dns_over_proxy = false;
            }
        }
    }

    /// Move a file that still has the old default listener to the new one,
    /// unless something in it already uses that port.
    pub(super) fn adopt_default_port(&mut self) {
        if self.schema_version >= 6 || self.mixed_listen_addr != OLD_DEFAULT_LISTENER {
            return;
        }
        let taken = self
            .proxy_ports
            .iter()
            .flat_map(|p| p.addresses())
            .any(|addr| addr.port() == DEFAULT_PORT)
            || self
                .port_forwards
                .iter()
                .filter_map(|f| f.listen_addr.parse::<std::net::SocketAddr>().ok())
                .any(|addr| addr.port() == DEFAULT_PORT)
            || self.proxies.iter().any(|node| node.port == DEFAULT_PORT)
            || self.dns_and_leak.server.listen_port == DEFAULT_PORT;
        if !taken {
            self.mixed_listen_addr = format!("127.0.0.1:{DEFAULT_PORT}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_port_stacks() {
        use EngineMode::*;
        for primary in [Tun, WinDivert, NftRedirect, EbpfRedirect] {
            assert!(primary.can_stack(MixedInbound), "{primary:?}");
            assert!(!primary.can_stack(Tun) && !primary.can_stack(WinDivert));
            assert!(!primary.can_stack(WfpFirewall));
        }
        assert!(!WfpFirewall.can_stack(WfpFirewall));
        assert!(!MixedInbound.can_stack(MixedInbound));
    }

    #[test]
    fn companions_skip_what_does_not_fit_and_a_port_that_is_already_served() {
        let mut cfg = AppConfig::default();
        assert_eq!(cfg.companions(), [EngineMode::MixedInbound]);
        // Legacy stacked WfpFirewall entries deserialize cleanly and are skipped.
        cfg.set_stacked(EngineMode::WfpFirewall, true);
        assert_eq!(cfg.companions(), [EngineMode::MixedInbound]);
        cfg.active_engine = EngineMode::MixedInbound;
        assert!(cfg.companions().is_empty());
        cfg.active_engine = EngineMode::Tun;
        cfg.proxy_ports.push(crate::ProxyPort {
            id: "a".into(),
            name: "a".into(),
            enabled: true,
            listen_addr: cfg.mixed_listen_addr.clone(),
            ..Default::default()
        });
        assert!(cfg.companions().is_empty());
    }

    #[test]
    fn only_the_default_port_has_others_to_fall_back_to() {
        let mut cfg = AppConfig::default();
        assert_eq!(
            cfg.main_port_fallbacks(),
            [8766, 8767, 8768, 8769, 8770, 8761, 8762, 8763, 8764]
        );
        cfg.proxy_ports.push(crate::ProxyPort {
            listen_addr: "127.0.0.1:8766".into(),
            ..Default::default()
        });
        assert_eq!(cfg.main_port_fallbacks()[0], 8767);
        for chosen in ["127.0.0.1:8766", "127.0.0.1:17890", "[::1]:8765"] {
            cfg.mixed_listen_addr = chosen.into();
            assert!(cfg.main_port_fallbacks().is_empty(), "{chosen}");
        }
    }

    #[test]
    fn only_the_untouched_old_default_moves_to_the_new_port() {
        let load = |text: &str| super::super::native::decode_toml(text).unwrap();
        let old = load("schema_version = 5\nmixed_listen_addr = '127.0.0.1:17890'\n");
        assert_eq!(old.mixed_listen_addr, "127.0.0.1:8765");
        assert_eq!(old.stacked_engines, default_stack());
        for kept in ["127.0.0.1:7890", "localhost:17890", "[::1]:17890"] {
            let cfg = load(&format!(
                "schema_version = 5\nmixed_listen_addr = '{kept}'\n"
            ));
            assert_eq!(cfg.mixed_listen_addr, kept);
        }
        // Someone who chose 17890 again after the change keeps it.
        let chosen = load("schema_version = 6\nmixed_listen_addr = '127.0.0.1:17890'\n");
        assert_eq!(chosen.mixed_listen_addr, "127.0.0.1:17890");
        let off = load("schema_version = 6\nstacked_engines = []\n");
        assert!(off.companions().is_empty());
    }

    #[test]
    fn only_the_old_default_mtu_moves_to_the_new_one() {
        let load = |text: &str| super::super::native::decode_toml(text).unwrap();
        let new = crate::tun_tuning::TUN_MTU_MAX;
        assert_eq!(load("schema_version = 6\ntun_mtu = 1500\n").tun_mtu, new);
        assert_eq!(load("schema_version = 6\ntun_mtu = 1400\n").tun_mtu, 1400);
        // Someone who set 1500 again after the change keeps it.
        assert_eq!(load("schema_version = 7\ntun_mtu = 1500\n").tun_mtu, 1500);
        assert_eq!(load("schema_version = 7\n").tun_mtu, new);
    }

    #[test]
    fn a_password_needs_both_fields_within_the_protocol_limits() {
        let auth = |u: &str, p: &str| PortAuth {
            username: u.into(),
            password: p.into(),
        };
        assert!(auth("me", "secret:with colon").validate().is_ok());
        for bad in [
            auth("", "x"),
            auth("x", ""),
            auth("a:b", "x"),
            auth("x", "a\nb"),
            auth(&"a".repeat(256), "x"),
        ] {
            assert!(bad.validate().is_err());
        }
        assert!(!format!("{:?}", auth("me", "hunter2")).contains("hunter2"));
    }

    #[test]
    fn fallback_and_legacy_migration_skip_builtin_dns_listen_port() {
        let mut cfg = AppConfig::default();
        cfg.dns_and_leak.server.listen_port = 8766;
        assert!(!cfg.main_port_fallbacks().contains(&8766));
        assert_eq!(cfg.main_port_fallbacks()[0], 8767);

        let occupied_by_dns = super::super::native::decode_toml(
            "schema_version = 5\nmixed_listen_addr = '127.0.0.1:17890'\n[dns_and_leak.server]\nlisten_port = 8765\n",
        )
        .unwrap();
        assert_eq!(occupied_by_dns.mixed_listen_addr, "127.0.0.1:17890");
    }

    #[test]
    fn old_blocking_protection_defaults_migrate_to_follow_rules_and_keep_v8_choices() {
        let load = |text: &str| super::super::native::decode_toml(text).unwrap();
        let migrated = load(
            "schema_version = 7\n[dns_and_leak]\nquic_policy = 'DropUdp443ToForceTcp'\n[advanced_protection]\nblock_non_a_aaaa_dns_over_proxy = true\n",
        );
        assert_eq!(migrated.schema_version, 8);
        assert_eq!(
            migrated.dns_and_leak.quic_policy,
            crate::QuicFallbackPolicy::FollowRules
        );
        assert!(!migrated.advanced_protection.block_non_a_aaaa_dns_over_proxy);

        let direct_quic = load("schema_version = 7\n[dns_and_leak]\nquic_policy = 'DirectUdp'\n");
        assert_eq!(
            direct_quic.dns_and_leak.quic_policy,
            crate::QuicFallbackPolicy::DirectUdp
        );

        let kept_v8 = load(
            "schema_version = 8\n[dns_and_leak]\nquic_policy = 'DropUdp443ToForceTcp'\n[advanced_protection]\nblock_non_a_aaaa_dns_over_proxy = true\n",
        );
        assert_eq!(
            kept_v8.dns_and_leak.quic_policy,
            crate::QuicFallbackPolicy::DropUdp443ToForceTcp
        );
        assert!(kept_v8.advanced_protection.block_non_a_aaaa_dns_over_proxy);
    }

    #[test]
    fn fallback_and_legacy_migration_skip_port_forward_listen_port() {
        let mut cfg = AppConfig::default();
        cfg.port_forwards.push(crate::PortForward {
            listen_addr: "127.0.0.1:8766".into(),
            ..Default::default()
        });
        assert!(!cfg.main_port_fallbacks().contains(&8766));
        assert_eq!(cfg.main_port_fallbacks()[0], 8767);

        let occupied_by_fwd = super::super::native::decode_toml(
            "schema_version = 5\nmixed_listen_addr = '127.0.0.1:17890'\n[[port_forwards]]\nid = 'f1'\nname = 'f1'\nlisten_addr = '127.0.0.1:8765'\ntarget_host = 'example.com'\ntarget_port = 443\n",
        )
        .unwrap();
        assert_eq!(occupied_by_fwd.mixed_listen_addr, "127.0.0.1:17890");
    }
}
