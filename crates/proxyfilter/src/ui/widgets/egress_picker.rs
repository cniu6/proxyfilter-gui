//! Egress adapter choice on top of the adapter cards: one adapter, or several
//! that back each other up or add up their speed.
use super::nic_picker::{nic_picker, NicOption, NicPicked, NicPicker, NoAdapter};
use super::segmented::segmented;
use crate::i18n::ports as tr;
use crate::ui::{components::hint, tokens::BODY, ProxyFilterApp};
use gpui_kit::component::{h_flex, switch::Switch, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{join_nics, nic_members, nic_strategy, NicStrategy, MAX_NIC_SET};
use std::rc::Rc;

pub(crate) struct EgressPicker<'a> {
    /// Element-id namespace; unique for each picker on screen.
    pub key: &'static str,
    /// The stored value: one adapter id or a set of them.
    pub value: Option<&'a str>,
    /// Title and summary of the card that uses no particular adapter.
    pub no_adapter: Option<(&'static str, &'static str)>,
    /// The adapters offered; selection and order are filled in here.
    pub options: Vec<NicOption<'a>>,
    /// Whether the adapter list has been read.
    pub loaded: bool,
}

/// Add or remove one adapter, keeping the strategy and the order chosen.
fn toggle(value: Option<&str>, id: &str) -> Option<String> {
    let mut members = value.map(nic_members).unwrap_or_default();
    // Two or more adapters start out sharing the load.
    let strategy = value.and_then(nic_strategy).unwrap_or(NicStrategy::Balance);
    match members.iter().position(|m| *m == id) {
        Some(at) => {
            members.remove(at);
        }
        None if members.len() < MAX_NIC_SET => members.push(id),
        None => {}
    }
    join_nics(strategy, &members)
}

/// The value without the adapters the list no longer has.
fn without_gone(value: Option<&str>, present: &[String]) -> Option<String> {
    let strategy = value.and_then(nic_strategy).unwrap_or_default();
    let mut members = value.map(nic_members).unwrap_or_default();
    members.retain(|m| present.iter().any(|id| id == m));
    join_nics(strategy, &members)
}

/// The name to show for a stored value; `None` when no member is known.
pub(crate) fn nic_set_name(
    value: &str,
    name_of: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    let Some(strategy) = nic_strategy(value) else {
        return name_of(value);
    };
    let names: Vec<Option<String>> = nic_members(value).into_iter().map(name_of).collect();
    names.iter().any(Option::is_some).then(|| {
        let arrow = match strategy {
            NicStrategy::Failover => " → ",
            NicStrategy::Balance | NicStrategy::Random => " ⇄ ",
        };
        names
            .into_iter()
            .map(|n| n.unwrap_or_else(|| tr::nic_unavailable().to_owned()))
            .collect::<Vec<_>>()
            .join(arrow)
    })
}

pub(crate) fn egress_picker(
    spec: EgressPicker,
    on_change: impl Fn(&mut ProxyFilterApp, Option<String>) + 'static,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let EgressPicker {
        key,
        value,
        no_adapter,
        mut options,
        loaded,
    } = spec;
    let on_change = Rc::new(on_change);
    let members = value.map(nic_members).unwrap_or_default();
    let many = members.len() > 1;
    for option in &mut options {
        let at = members.iter().position(|m| *m == option.nic.id);
        option.selected = at.is_some();
        option.order = at.filter(|_| many).map(|at| at + 1);
        if at.is_none() && members.len() >= MAX_NIC_SET {
            option.enabled = false;
        }
    }
    let present: Vec<String> = options.iter().map(|o| o.nic.id.clone()).collect();
    let gone = loaded && members.iter().any(|m| !present.iter().any(|id| id == m));
    let stored = value.map(str::to_owned);
    let pressed = on_change.clone();
    let grid = nic_picker(
        NicPicker {
            key,
            no_adapter: no_adapter.map(|(title, summary)| NoAdapter {
                title,
                summary,
                selected: value.is_none(),
            }),
            options,
            gone,
        },
        move |this, picked, _, _| {
            let next = match picked {
                NicPicked::NoAdapter => None,
                NicPicked::Adapter { id, .. } => toggle(stored.as_deref(), id),
                NicPicked::Gone => without_gone(stored.as_deref(), &present),
            };
            pressed(this, next);
        },
        cx,
    );
    v_flex()
        .gap_2()
        .child(grid)
        .child(hint(tr::nic_multi_hint(), cx))
        .when(many, |column| {
            let ids: Vec<String> = members.iter().map(|m| (*m).to_owned()).collect();
            let strategy = value.and_then(nic_strategy).unwrap_or_default();
            column.child(sharing(key, strategy, ids, on_change.clone(), cx))
        })
}

/// How several adapters work together: add up their speed (balanced or at
/// random), or keep the later ones as backups.
fn sharing(
    key: &'static str,
    strategy: NicStrategy,
    ids: Vec<String>,
    change: Rc<impl Fn(&mut ProxyFilterApp, Option<String>) + 'static>,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let stacked = strategy != NicStrategy::Failover;
    let switched = change.clone();
    let members = ids.clone();
    let toggle = Switch::new(SharedString::from(format!("{key}-stack")))
        .accessibility_label(tr::nic_stack())
        .checked(stacked)
        .on_change(cx.listener(move |this, on: &bool, _, cx| {
            let next = if *on {
                NicStrategy::Balance
            } else {
                NicStrategy::Failover
            };
            switched(this, join_nics(next, &members));
            cx.notify();
        }));
    v_flex()
        .gap_2()
        .child(
            h_flex()
                .items_center()
                .gap_3()
                .flex_wrap()
                .child(div().text_size(BODY).child(tr::nic_stack()))
                .child(toggle)
                .when(stacked, |row| {
                    row.child(segmented(
                        format!("{key}-strategy"),
                        &[
                            (NicStrategy::Balance, tr::nic_balance()),
                            (NicStrategy::Random, tr::nic_random()),
                        ],
                        strategy,
                        move |this, pick, _, _| change(this, join_nics(pick, &ids)),
                        cx,
                    ))
                }),
        )
        .child(hint(
            match strategy {
                NicStrategy::Failover => tr::nic_failover_hint(),
                NicStrategy::Balance => tr::nic_balance_hint(),
                NicStrategy::Random => tr::nic_random_hint(),
            },
            cx,
        ))
}

#[cfg(test)]
mod tests {
    use super::{nic_set_name, toggle, without_gone};

    #[test]
    fn pressing_cards_builds_and_shrinks_a_set() {
        let one = toggle(None, "a");
        assert_eq!(one.as_deref(), Some("a"));
        let two = toggle(one.as_deref(), "b");
        assert_eq!(two.as_deref(), Some("balance/a/b"));
        assert_eq!(
            toggle(Some("failover/a/b"), "c").as_deref(),
            Some("failover/a/b/c")
        );
        assert_eq!(toggle(two.as_deref(), "a").as_deref(), Some("b"));
        assert_eq!(toggle(Some("a"), "a"), None);
    }

    #[test]
    fn adapters_that_left_the_list_can_be_dropped() {
        let present = ["b".to_owned()];
        assert_eq!(
            without_gone(Some("balance/a/b"), &present).as_deref(),
            Some("b")
        );
        assert_eq!(without_gone(Some("a"), &present), None);
    }

    #[test]
    fn a_set_is_named_in_its_order() {
        let name = |id: &str| (id != "gone").then(|| id.to_uppercase());
        assert_eq!(nic_set_name("failover/b/a", name).as_deref(), Some("B → A"));
        assert_eq!(nic_set_name("a", name).as_deref(), Some("A"));
        assert_eq!(nic_set_name("balance/gone/gone", name), None);
    }
}
