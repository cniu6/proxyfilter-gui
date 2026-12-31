//! Draft for one `ProxyChain`: a name, notes and an ordered hop list. Saving
//! goes through the same validated apply path as nodes and groups, so a chain
//! that names a missing hop or nests a chain is rejected with its issue code.
use super::fields::{fresh_id, Field};
use super::ProxyFilterApp;
use crate::i18n::{chains as tr, nodes as node_tr};
use crate::problem::Problem;
use gpui_kit::*;
use proxyfilter_core::{ProxyChain, MAX_CHAIN_HOPS, MIN_CHAIN_HOPS};

pub(super) struct ChainDraft {
    pub original: Option<ProxyChain>,
    pub name: Field,
    pub notes: Field,
    pub hops: Vec<String>,
}

impl ChainDraft {
    pub(super) fn new(source: Option<ProxyChain>, window: &mut Window, cx: &mut App) -> Self {
        let chain = source.as_ref();
        Self {
            name: Field::new(
                chain.map(|c| c.name.clone()).unwrap_or_default(),
                tr::name,
                window,
                cx,
            ),
            notes: Field::new(
                chain.map(|c| c.notes.clone()).unwrap_or_default(),
                tr::notes,
                window,
                cx,
            ),
            hops: chain.map(|c| c.hops.clone()).unwrap_or_default(),
            original: source,
        }
    }

    pub(in crate::ui) fn refresh_language(&self, window: &mut Window, cx: &mut App) {
        self.name.refresh(window, cx);
        self.notes.refresh(window, cx);
    }

    /// The saved chain changed or went away since the editor opened.
    pub(in crate::ui) fn outdated(&self, cfg: &proxyfilter_core::AppConfig) -> bool {
        crate::ui::shell::returns::changed(
            self.original.as_ref(),
            self.original
                .as_ref()
                .and_then(|old| cfg.proxy_chains.iter().find(|c| c.id == old.id)),
        )
    }

    pub(in crate::ui) fn is_dirty(&self, cx: &App) -> bool {
        match &self.original {
            Some(chain) => {
                self.name.text(cx) != chain.name.trim()
                    || self.notes.text(cx) != chain.notes.trim()
                    || self.hops != chain.hops
            }
            None => {
                !self.name.text(cx).is_empty()
                    || !self.notes.text(cx).is_empty()
                    || !self.hops.is_empty()
            }
        }
    }

    /// Add a hop at the exit end, or take it out when it is already listed.
    pub(in crate::ui) fn toggle(&mut self, id: &str) {
        if let Some(at) = self.hops.iter().position(|h| h == id) {
            self.hops.remove(at);
        } else if self.hops.len() < MAX_CHAIN_HOPS {
            self.hops.push(id.to_owned());
        }
    }

    /// Add a hop at the entry end.
    pub(in crate::ui) fn add_front(&mut self, id: &str) {
        if self.hops.len() < MAX_CHAIN_HOPS && !self.hops.iter().any(|h| h == id) {
            self.hops.insert(0, id.to_owned());
        }
    }

    /// Drag-and-drop: move the hop at `from` into the slot at `to`.
    pub(in crate::ui) fn move_hop(&mut self, from: usize, to: usize) {
        crate::ui::widgets::reorder::move_item(&mut self.hops, from, to);
    }

    fn read(&self, cx: &App) -> anyhow::Result<ProxyChain> {
        read_fields(
            self.original.as_ref(),
            self.name.text(cx),
            self.notes.text(cx),
            &self.hops,
        )
    }
}

/// Field checks that need no config; hop existence and nesting are checked by
/// the core validator when the change is applied.
fn read_fields(
    original: Option<&ProxyChain>,
    name: String,
    notes: String,
    hops: &[String],
) -> anyhow::Result<ProxyChain> {
    anyhow::ensure!(
        !name.is_empty() && !name.chars().any(char::is_control),
        Problem::new(node_tr::name_error, "PF5011")
    );
    anyhow::ensure!(
        (MIN_CHAIN_HOPS..=MAX_CHAIN_HOPS).contains(&hops.len()),
        Problem::new(tr::length_error, "PF5013")
    );
    let mut chain = original.cloned().unwrap_or_else(|| ProxyChain {
        id: fresh_id("chain"),
        ..Default::default()
    });
    chain.name = name;
    chain.notes = notes;
    chain.hops = hops.to_vec();
    Ok(chain)
}

impl ProxyFilterApp {
    pub(super) fn save_chain(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let frame = self.frame();
        if !self.allows(frame) {
            return;
        }
        let Some(draft) = &self.chain else { return };
        let chain = match draft.read(cx) {
            Ok(value) => value,
            Err(err) => return self.problem(&err),
        };
        let editing = draft.original.is_some();
        let mut cfg = self.core.config.read().clone();
        if editing {
            let Some(target) = cfg.proxy_chains.iter_mut().find(|c| c.id == chain.id) else {
                return self.problem(&Problem::new(node_tr::missing_node, "PF5005").into());
            };
            *target = chain;
        } else {
            cfg.proxy_chains.insert(0, chain);
        }
        self.apply_async(frame, cfg, tr::saved(), window, cx, |app, ok, _| {
            if ok {
                app.chain = None;
            }
        });
    }

    pub(in crate::ui) fn request_close_chain_editor(&mut self, cx: &mut Context<Self>) {
        let dirty = self.chain.as_ref().is_some_and(|d| d.is_dirty(cx));
        if dirty {
            self.confirm = Some(super::Confirm::DiscardChain);
        } else {
            self.chain = None;
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::read_fields;
    use crate::problem::Problem;

    #[test]
    fn chain_fields_need_a_name_and_two_to_eight_hops() {
        let hops = |n: usize| (0..n).map(|i| format!("n{i}")).collect::<Vec<_>>();
        let code = |r: anyhow::Result<_>| Problem::from_error(&r.unwrap_err()).code().to_owned();
        assert_eq!(
            code(read_fields(None, String::new(), String::new(), &hops(2))),
            "PF5011"
        );
        assert_eq!(
            code(read_fields(None, "c".into(), String::new(), &hops(1))),
            "PF5013"
        );
        assert_eq!(
            code(read_fields(None, "c".into(), String::new(), &hops(9))),
            "PF5013"
        );
        let chain = read_fields(None, "c".into(), "n".into(), &hops(3)).unwrap();
        assert!(chain.id.starts_with("chain-"));
        assert_eq!(chain.hops, hops(3));
        let edited = read_fields(Some(&chain), "d".into(), String::new(), &hops(2)).unwrap();
        assert_eq!(edited.id, chain.id);
    }
}
