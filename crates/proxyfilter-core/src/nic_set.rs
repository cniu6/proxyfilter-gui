//! Several egress adapters chosen for one binding, stored in the same string
//! field as a single adapter id: `failover/{id}/{id}`, `balance/{id}/{id}` or
//! `random/{id}/{id}`.
//! Adapter ids (Windows GUIDs, unix interface names) never contain `/`. An
//! older build reads such a value as a missing adapter and applies the rule's
//! own missing-adapter policy.

/// The most adapters one binding can name; keeps the value within the length
/// limit of the fields that store it.
pub const MAX_NIC_SET: usize = 6;

/// How the adapters of a set share new connections.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NicStrategy {
    /// The first one that is up, in the order chosen.
    #[default]
    Failover,
    /// Each new connection takes the next one that is up.
    Balance,
    /// Each new connection takes any one that is up.
    Random,
}

impl NicStrategy {
    const ALL: [Self; 3] = [Self::Failover, Self::Balance, Self::Random];

    fn prefix(self) -> &'static str {
        match self {
            Self::Failover => "failover/",
            Self::Balance => "balance/",
            Self::Random => "random/",
        }
    }
}

fn split(value: &str) -> Option<(NicStrategy, &str)> {
    NicStrategy::ALL
        .into_iter()
        .find_map(|s| value.strip_prefix(s.prefix()).map(|rest| (s, rest)))
}

/// `None` for a single adapter.
pub fn nic_strategy(value: &str) -> Option<NicStrategy> {
    split(value).map(|(strategy, _)| strategy)
}

/// The adapters a binding names, in the order chosen.
pub fn nic_members(value: &str) -> Vec<&str> {
    match split(value) {
        Some((_, rest)) => rest.split('/').filter(|id| !id.is_empty()).collect(),
        None => vec![value],
    }
}

/// The value to store for a choice: nothing, one plain id, or a set.
pub fn join_nics<S: AsRef<str>>(strategy: NicStrategy, ids: &[S]) -> Option<String> {
    let ids: Vec<&str> = ids.iter().map(AsRef::as_ref).take(MAX_NIC_SET).collect();
    match ids.as_slice() {
        [] => None,
        [one] => Some((*one).to_owned()),
        many => Some(format!("{}{}", strategy.prefix(), many.join("/"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_adapter_stays_a_plain_id() {
        assert_eq!(
            join_nics(NicStrategy::Balance, &["{a}"]).as_deref(),
            Some("{a}")
        );
        assert_eq!(nic_members("{a}"), ["{a}"]);
        assert_eq!(nic_strategy("{a}"), None);
        assert_eq!(join_nics::<&str>(NicStrategy::Failover, &[]), None);
    }

    #[test]
    fn a_set_keeps_its_strategy_and_order() {
        let set = join_nics(NicStrategy::Failover, &["eth1", "eth0"]).unwrap();
        assert_eq!(nic_strategy(&set), Some(NicStrategy::Failover));
        assert_eq!(nic_members(&set), ["eth1", "eth0"]);
        let set = join_nics(NicStrategy::Balance, &["a", "b"]).unwrap();
        assert_eq!(nic_strategy(&set), Some(NicStrategy::Balance));
        let set = join_nics(NicStrategy::Random, &["a", "b"]).unwrap();
        assert_eq!(set, "random/a/b");
        assert_eq!(nic_strategy(&set), Some(NicStrategy::Random));
    }

    #[test]
    fn a_full_set_of_windows_ids_fits_the_stored_field() {
        let guid = "{FFF4C3DC-7FD4-4931-AAEB-83B8107F9054}";
        let set = join_nics(NicStrategy::Failover, &[guid; 9]).unwrap();
        assert_eq!(nic_members(&set).len(), MAX_NIC_SET);
        assert!(set.len() <= 256);
    }
}
