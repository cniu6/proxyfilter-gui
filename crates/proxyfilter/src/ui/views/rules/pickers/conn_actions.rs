//! Draft interactions for the connection picker: 「加入草稿」 appends the
//! checked conditions, 【用它新建规则】 opens a pre-filled Block draft.
use crate::i18n::rules::pickers as tr;
use crate::ui::ProxyFilterApp;
use gpui_kit::*;
use proxyfilter_core::TransportProtocol;

impl ProxyFilterApp {
    /// 「加入草稿」: append the checked conditions to the open draft's
    /// apps/hosts/ports fields; `append_terms` deduplicates. The protocol
    /// narrows only when the user checked it and the draft is still TCP+UDP.
    pub(in crate::ui::views::rules) fn apply_conn_terms(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = &mut self.rule else {
            return;
        };
        let terms = {
            let conn = &self.rule_screen.connections;
            let Some(picked) = &conn.selected else {
                return;
            };
            picked.additions(&conn.cond)
        };
        if let Some(protocol) = terms.protocol {
            if draft.protocol == TransportProtocol::Any {
                draft.protocol = protocol;
                draft.touch_action();
            }
        }
        let mut appended = 0usize;
        let mut failed = false;
        for (field, additions) in [
            (&draft.apps, &terms.apps),
            (&draft.hosts, &terms.hosts),
            (&draft.ports, &terms.ports),
        ] {
            if additions.is_empty() {
                continue;
            }
            appended += additions.len();
            if !field.append_terms(additions, window, cx) {
                failed = true;
            }
        }
        if failed {
            self.error(tr::invalid_condition());
        } else if appended > 0 {
            self.message(tr::appended_conditions(appended));
        }
        cx.notify();
    }

    /// List page only: turn the picked row into a pre-filled Block draft.
    pub(in crate::ui::views::rules) fn seed_rule_from_conn(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let seed = self
            .rule_screen
            .connections
            .selected
            .as_ref()
            .map(|picked| picked.seed());
        if let Some(seed) = seed {
            self.begin_rule_seed(seed, window, cx);
        }
    }
}
