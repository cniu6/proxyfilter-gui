//! Built-in rule templates for the toolbar 「模板 ▾」 menu. Picking one only
//! opens a pre-filled draft at the top of the rule list; nothing is saved
//! until the user reviews and submits the editor like any other rule.
use crate::i18n::rules::templates as tr;
use crate::ui::rule_draft::{join_terms, PlaceChoice, RuleSeed};
use crate::ui::ProxyFilterApp;
use proxyfilter_core::{RuleAction, TransportProtocol};
use proxyfilter_engine::known_proxy_cores;

/// One menu entry; `seed` is cloned into the click handler when the menu
/// opens so detected proxy-core names are picked up fresh each time.
pub(super) struct Template {
    pub label: &'static str,
    pub seed: RuleSeed,
}

/// Names flagged `is_proxy_core` by the last explicit process read. An empty
/// result falls back to the engine's static core list — the template still
/// works before the user ever reads processes.
fn detected_cores(app: &ProxyFilterApp) -> Vec<String> {
    app.proc_modal
        .as_ref()
        .map(|modal| {
            modal
                .items
                .iter()
                .filter(|item| item.proxy_core && super::pickers::usable_name(&item.name))
                .map(|item| item.name.clone())
                .collect()
        })
        .unwrap_or_default()
}

fn seed(
    name: &str,
    apps: String,
    hosts: &str,
    ports: &str,
    protocol: TransportProtocol,
    action: RuleAction,
) -> RuleSeed {
    RuleSeed {
        name: name.to_owned(),
        apps,
        hosts: hosts.to_owned(),
        ports: ports.to_owned(),
        protocol,
        action,
        place: PlaceChoice::Top,
    }
}

/// The four starter rules, in menu order. `detected` is the process picker's
/// flagged names; pass an empty slice to exercise the static fallback.
pub(super) fn templates(detected: &[String]) -> Vec<Template> {
    let cores: Vec<String> = if detected.is_empty() {
        known_proxy_cores()
            .iter()
            .map(|name| {
                if cfg!(windows) {
                    // The shared list names Unix-only cores without `.exe`.
                    if name.to_ascii_lowercase().ends_with(".exe") {
                        (*name).to_owned()
                    } else {
                        format!("{name}.exe")
                    }
                } else {
                    name.strip_suffix(".exe").unwrap_or(name).to_owned()
                }
            })
            .collect()
    } else {
        detected.to_vec()
    };
    let core_apps = join_terms(&cores);
    vec![
        Template {
            label: tr::proxy_core_direct(),
            seed: seed(
                tr::anti_loop_direct(),
                core_apps,
                "",
                "",
                TransportProtocol::Any,
                RuleAction::Direct,
            ),
        },
        Template {
            label: tr::local_lan_direct(),
            seed: seed(
                tr::local_lan_direct(),
                String::new(),
                "localhost;127.0.0.0/8;::1;10.0.0.0/8;172.16.0.0/12;192.168.0.0/16",
                "",
                TransportProtocol::Any,
                RuleAction::Direct,
            ),
        },
        Template {
            label: tr::block_quic(),
            seed: seed(
                tr::block_quic_hint(),
                String::new(),
                "",
                "443",
                TransportProtocol::Udp,
                RuleAction::Block,
            ),
        },
        Template {
            label: tr::dns_direct(),
            seed: seed(
                tr::dns_direct_hint(),
                String::new(),
                "",
                "53",
                TransportProtocol::Any,
                RuleAction::Direct,
            ),
        },
    ]
}

/// Menu entries for the current app state; the detected-name list is read
/// once per dropdown open.
pub(super) fn menu(app: &ProxyFilterApp) -> Vec<Template> {
    templates(&detected_cores(app))
}

#[cfg(test)]
mod tests {
    use super::templates;
    use crate::ui::rule_draft::rule_from_seed;
    use proxyfilter_core::{rules::validate_rules, RuleAction, TransportProtocol};

    fn all_rules() -> Vec<proxyfilter_core::RoutingRule> {
        templates(&[])
            .iter()
            .map(|t| rule_from_seed(&t.seed))
            .collect()
    }

    #[test]
    fn every_template_builds_a_valid_rule() {
        let rules = all_rules();
        assert_eq!(rules.len(), 4);
        validate_rules(&rules, &[], &RuleAction::Direct).expect("模板规则必须通过校验");
    }

    #[test]
    fn template_names_stay_short_and_templates_have_conditions() {
        for template in templates(&[]) {
            assert!(template.seed.name.chars().count() <= 32);
            let rule = rule_from_seed(&template.seed);
            let conditioned = !rule.processes.is_empty()
                || !rule.domains.is_empty()
                || !rule.cidrs.is_empty()
                || !rule.ports.is_empty();
            assert!(conditioned, "{} 必须带至少一项条件", template.label);
        }
    }

    #[test]
    fn loop_guard_prefers_detected_names_then_known_cores() {
        let detected = vec!["custom-core.exe".to_owned(), "mihomo.exe".to_owned()];
        let with_detected = templates(&detected);
        assert!(with_detected[0].seed.apps.contains("custom-core.exe"));
        assert!(with_detected[0].seed.apps.contains("mihomo.exe"));
        // No detection yet: fall back to the engine's static core list.
        let fallback = templates(&[]);
        assert!(!fallback[0].seed.apps.is_empty());
        assert_ne!(fallback[0].seed.apps, with_detected[0].seed.apps);
    }

    #[test]
    fn templates_carry_no_personal_paths() {
        // Detected names arrive pre-filtered by `usable_name` (no separators),
        // so even a hostile-looking detection cannot smuggle a path through.
        for template in templates(&["custom-core.exe".to_owned()]) {
            for text in [
                &template.seed.name,
                &template.seed.apps,
                &template.seed.hosts,
                &template.seed.ports,
            ] {
                assert!(!text.contains('\\') && !text.contains("Users"), "{text}");
            }
        }
    }

    #[test]
    fn quic_template_is_udp_443_block_and_dns_is_port_53_direct() {
        let list = templates(&[]);
        let quic = list.iter().find(|t| t.label == "阻断 QUIC").unwrap();
        assert_eq!(quic.seed.protocol, TransportProtocol::Udp);
        assert_eq!(quic.seed.ports, "443");
        assert_eq!(quic.seed.action, RuleAction::Block);
        let dns = list.iter().find(|t| t.label == "DNS 直连").unwrap();
        assert_eq!(dns.seed.ports, "53");
        assert_eq!(dns.seed.action, RuleAction::Direct);
    }
}
