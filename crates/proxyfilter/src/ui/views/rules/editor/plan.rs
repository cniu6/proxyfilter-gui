//! Layout decisions as data: which sections a draft shows, in which order,
//! and which controls are enabled. The renderer walks this plan; tests pin
//! the rules so the form cannot silently grow or hide a section.
use crate::i18n::rules::editor as tr;
use crate::ui::rule_draft::ActionPick;
use proxyfilter_core::TransportProtocol;

/// One section of the single editor card, in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Section {
    Basic,
    Apps,
    Hosts,
    Ports,
    Action,
}

/// The default-action draft only edits an action: no conditions, no UDP
/// split and no proxy egress nic (the model has no fields for them).
pub(super) fn sections(is_default: bool) -> &'static [Section] {
    if is_default {
        &[Section::Action]
    } else {
        &[
            Section::Basic,
            Section::Apps,
            Section::Hosts,
            Section::Ports,
            Section::Action,
        ]
    }
}

/// 14px semibold title plus the 12px gray explanation under it.
pub(super) fn heading(section: Section, is_default: bool) -> (&'static str, &'static str) {
    match section {
        Section::Basic => (tr::basic(), tr::name_hint()),
        Section::Apps => (tr::applications(), tr::app_hint()),
        Section::Hosts => (tr::target_host(), tr::host_hint()),
        Section::Ports => (tr::target_port(), tr::port_hint()),
        Section::Action => {
            if is_default {
                (tr::action(), tr::default_action_hint())
            } else {
                (tr::protocol_and_action(), tr::protocol_hint())
            }
        }
    }
}

/// 「紧随选中规则」 needs a highlighted rule in the saved list.
pub(super) fn after_selected_enabled(has_selection: bool) -> bool {
    has_selection
}

/// The UDP split only exists while the rule matches both TCP and UDP.
pub(super) fn udp_split_visible(protocol: TransportProtocol) -> bool {
    protocol == TransportProtocol::Any
}

/// Switching away from TCP+UDP silently dropping `udp_action` is only
/// honest when the user is told; the editor shows a one-time notice.
pub(super) fn protocol_keeps_udp(protocol: TransportProtocol) -> bool {
    protocol == TransportProtocol::Any
}

/// Block never binds an egress nic, so its controls stay disabled.
pub(super) fn nic_picker_enabled(kind: ActionPick) -> bool {
    kind != ActionPick::Block
}

/// A stored candidate list may hold ids the UDP filter would reject; the
/// editor reports them instead of silently dropping the entries.
pub(super) fn ineligible_udp_candidates(
    candidates: &[String],
    eligible: &dyn Fn(&str) -> bool,
) -> usize {
    candidates.iter().filter(|id| !eligible(id)).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_order_and_default_action_scope() {
        assert_eq!(
            sections(false),
            &[
                Section::Basic,
                Section::Apps,
                Section::Hosts,
                Section::Ports,
                Section::Action
            ]
        );
        assert_eq!(sections(true), &[Section::Action]);
        for section in sections(false) {
            let (title, subtitle) = heading(*section, false);
            assert!(!title.is_empty() && !subtitle.is_empty());
        }
        assert!(heading(Section::Action, true).1.contains("节点里设置"));
    }

    #[test]
    fn placement_and_udp_visibility_follow_the_draft_state() {
        assert!(after_selected_enabled(true));
        assert!(!after_selected_enabled(false));
        assert!(udp_split_visible(TransportProtocol::Any));
        for protocol in [
            TransportProtocol::Tcp,
            TransportProtocol::Udp,
            TransportProtocol::Quic,
            TransportProtocol::Icmp,
        ] {
            assert!(!udp_split_visible(protocol));
            assert!(!protocol_keeps_udp(protocol));
        }
        assert!(protocol_keeps_udp(TransportProtocol::Any));
    }

    #[test]
    fn block_disables_the_nic_picker_and_udp_candidates_are_counted() {
        assert!(!nic_picker_enabled(ActionPick::Block));
        for kind in [ActionPick::Direct, ActionPick::Proxy, ActionPick::Adaptive] {
            assert!(nic_picker_enabled(kind));
        }
        let eligible = |id: &str| id != "bad";
        assert_eq!(
            ineligible_udp_candidates(&["ok".into(), "bad".into(), "ok2".into()], &eligible),
            1
        );
        assert_eq!(ineligible_udp_candidates(&[], &eligible), 0);
    }
}
