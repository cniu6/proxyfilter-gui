//! The way back from a visit to the node page. A picker sends the user there
//! to look at or fix a node; what was open (the editor, the dialog, the picker
//! itself) is set aside with its unsaved edits and put back by "Back", one
//! step per visit. Going anywhere by hand ends the way back.
use super::{NavTab, ProxyFilterApp};
use crate::i18n::{nodes as tr, rules::programs as programs_tr};
use crate::ui::node_draft::{GroupDraft, NodeDraft};
use crate::ui::views::rules::proc_modal::ProcModalState;
use crate::ui::views::rules::StashedPopover;
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::upstream_picker::Menu;
use crate::ui::{chain_draft::ChainDraft, ProxyKindFilter};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::*;

/// One step of the way back.
pub(in crate::ui) struct Origin {
    tab: NavTab,
    menu: Option<Menu>,
    popover: StashedPopover,
    programs: Option<ProcModalState>,
    editors: Editors,
}

/// The node page's editors; its table shows only while none is open.
struct Editors {
    node: Option<NodeDraft>,
    group: Option<GroupDraft>,
    chain: Option<ChainDraft>,
}

impl Origin {
    /// What "Back" returns to.
    fn label(&self) -> &'static str {
        if self.programs.is_some() {
            return programs_tr::title();
        }
        if self.tab == NavTab::Proxies {
            if self.editors.chain.is_some() {
                return tr::picker_chain_editor();
            }
            if self.editors.group.is_some() {
                return tr::group_editor();
            }
            if self.editors.node.is_some() {
                return tr::editor();
            }
        }
        self.tab.label().0
    }
}

impl ProxyFilterApp {
    /// Show the node page, on `id` when one is given, and remember the way
    /// back.
    pub(in crate::ui) fn visit_upstream(
        &mut self,
        id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy().is_some() {
            return;
        }
        let origin = Origin {
            tab: self.active_tab,
            menu: self.upstream_menu.take(),
            popover: self.rule_screen.stash_popover(),
            programs: self.proc_modal.take(),
            editors: Editors {
                node: self.node.take(),
                group: self.group.take(),
                chain: self.chain.take(),
            },
        };
        let mut steps = std::mem::take(&mut self.returns);
        self.navigate(NavTab::Proxies);
        steps.push(origin);
        self.returns = steps;
        // The entry has to be in the list to be shown.
        self.proxy_filter = ProxyKindFilter::All;
        self.proxy_search.set_text("", window, cx);
        self.proxy_terms.clear();
        self.node_batch.clear();
        self.interfaces = None;
        self.proxy_spot = id;
        if let Some(id) = self.proxy_spot.clone() {
            crate::ui::views::proxies::reveal(self, &id);
        }
        cx.notify();
    }

    pub(in crate::ui) fn back_label(&self) -> Option<String> {
        self.returns
            .last()
            .map(|origin| tr::picker_back(origin.label().to_owned()))
    }

    /// One step back. An editor opened since the visit closes first, asking
    /// when it holds changes.
    pub(in crate::ui) fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy().is_some() || self.returns.is_empty() {
            return;
        }
        if self.active_tab == NavTab::Proxies {
            if self.node.is_some() {
                return self.request_close_node_editor(cx);
            }
            if self.group.is_some() {
                return self.request_close_group_editor(cx);
            }
            if self.chain.is_some() {
                return self.request_close_chain_editor(cx);
            }
        }
        let mut steps = std::mem::take(&mut self.returns);
        let Some(origin) = steps.pop() else {
            return;
        };
        self.navigate(origin.tab);
        self.returns = steps;
        self.proxy_spot = None;
        self.interfaces = None;
        self.restore_editors(origin.editors);
        self.proc_modal = origin.programs;
        self.upstream_menu = origin.menu;
        let revision = self.core.config_revision();
        self.rule_screen.restore_popover(origin.popover, revision);
        self.rebase_port_drafts();
        window.blur(cx);
        cx.notify();
    }

    /// The user went somewhere by hand: there is no way back any more, but
    /// editors set aside return to their page with what was typed.
    pub(in crate::ui) fn forget_returns(&mut self) {
        for origin in std::mem::take(&mut self.returns).into_iter().rev() {
            self.restore_editors(origin.editors);
        }
        self.proxy_spot = None;
        self.upstream_menu = None;
    }

    /// An editor whose entry was changed or removed meanwhile is dropped, so
    /// saving it cannot undo the newer change.
    fn restore_editors(&mut self, editors: Editors) {
        let cfg = self.core.config.read();
        let mut outdated = false;
        if self.node.is_none() {
            self.node = editors.node.filter(|draft| {
                let old = draft.outdated(&cfg);
                outdated |= old;
                !old
            });
        }
        if self.group.is_none() {
            self.group = editors.group.filter(|draft| {
                let old = draft.outdated(&cfg);
                outdated |= old;
                !old
            });
        }
        if self.chain.is_none() {
            self.chain = editors.chain.filter(|draft| {
                let old = draft.outdated(&cfg);
                outdated |= old;
                !old
            });
        }
        drop(cfg);
        if outdated {
            self.message(tr::picker_stale());
        }
    }

    /// A port editor refuses to save over a newer configuration. Changing a
    /// node during a visit is not a change to the port it edits.
    fn rebase_port_drafts(&mut self) {
        let (revision, cfg) = self.core.config_snapshot();
        if let Some(draft) = &mut self.ports.draft {
            if draft.editing_id.is_none() || cfg.proxy_ports.contains(&draft.original) {
                draft.revision = revision;
            }
        }
        if let Some(draft) = &mut self.ports.forward_draft {
            if draft.editing_id.is_none() || cfg.port_forwards.contains(&draft.original) {
                draft.revision = revision;
            }
        }
    }

    /// The "Back to …" button, while there is somewhere to go back to.
    pub(in crate::ui) fn back_button(&self, cx: &mut Context<Self>) -> Option<Button> {
        let label = self.back_label()?;
        Some(
            Button::new("visit-back")
                .ghost()
                .icon(AssetIcon::ArrowLeft)
                .text_label(label)
                .tooltip("Alt+←")
                .on_click(cx.listener(|this, _, window, cx| this.go_back(window, cx))),
        )
    }
}

/// Whether the saved entry is no longer the one the editor was opened on.
/// Probe results are not part of the saved form, so they do not count.
pub(in crate::ui) fn changed<T: serde::Serialize>(
    opened_on: Option<&T>,
    saved_now: Option<&T>,
) -> bool {
    match opened_on {
        None => false,
        Some(old) => saved_now
            .is_none_or(|new| serde_json::to_value(old).ok() != serde_json::to_value(new).ok()),
    }
}

#[cfg(test)]
mod tests {
    use super::changed;

    #[test]
    fn only_a_saved_change_or_removal_outdates_an_editor() {
        let entry = ("tokyo", 1080);
        assert!(
            !changed(None, Some(&entry)),
            "a new entry is never outdated"
        );
        assert!(!changed(Some(&entry), Some(&("tokyo", 1080))));
        assert!(changed(Some(&entry), Some(&("tokyo", 1081))));
        assert!(changed(Some(&entry), None));
    }
}
