//! Several egress adapters chosen for one binding, stored in the same string
//! field as a single adapter id: `failover/{id}/{id}`, `balance/{id}/{id}` or
//! `random/{id}/{id}`.
//! Adapter ids (Windows GUIDs, unix interface names) never contain `/`. An
//! older build reads such a value as a missing adapter and applies the rule's
//! own missing-adapter policy.

/// The most adapters one binding can name; keeps the value within the length
/// limit of the fields that store it.
pub const MAX_NIC_SET: usize = 6;
/// Longest adapter binding string accepted (single id or strategy set).
pub const MAX_NIC_ID_BYTES: usize = 256;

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

fn valid_member(id: &str) -> bool {
    !id.is_empty() && id.trim() == id && !id.contains('/') && !id.chars().any(char::is_control)
}

/// Whether `value` is a well-formed single adapter id (not a multi-NIC set).
pub fn valid_single_nic(value: &str) -> bool {
    value.len() <= MAX_NIC_ID_BYTES && valid_member(value)
}

/// Whether `value` is a valid adapter binding: either a single adapter id or
/// `{strategy}/{id}[/{id}...]` with 1..=`MAX_NIC_SET` valid members and no
/// empty segments.
pub fn valid_nic_binding(value: &str) -> bool {
    if value.is_empty() || value.len() > MAX_NIC_ID_BYTES {
        return false;
    }
    match split(value) {
        Some((_, rest)) => {
            if rest.is_empty() {
                return false;
            }
            let mut count = 0usize;
            for part in rest.split('/') {
                if !valid_member(part) {
                    return false;
                }
                count += 1;
                if count > MAX_NIC_SET {
                    return false;
                }
            }
            count > 0
        }
        None => valid_member(value),
    }
}

/// The adapters a binding names, in the order chosen.
pub fn nic_members(value: &str) -> Vec<&str> {
    match split(value) {
        Some((_, rest)) => rest.split('/').filter(|id| !id.is_empty()).collect(),
        None if value.is_empty() => Vec::new(),
        None => vec![value],
    }
}

/// The value to store for a choice: nothing, one plain id, or a set.
/// Empty, untrimmed, control-containing, or slash-containing ids are dropped so
/// callers can never synthesize malformed NIC set strings.
pub fn join_nics<S: AsRef<str>>(strategy: NicStrategy, ids: &[S]) -> Option<String> {
    let ids: Vec<&str> = ids
        .iter()
        .map(AsRef::as_ref)
        .filter(|id| valid_member(id))
        .take(MAX_NIC_SET)
        .collect();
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
        assert!(valid_nic_binding(&set));
    }

    #[test]
    fn empty_and_malformed_nic_sets_are_rejected_and_filtered() {
        assert!(nic_members("").is_empty());
        assert!(nic_members("failover/").is_empty());
        assert!(nic_members("balance/").is_empty());
        assert!(nic_members("random/").is_empty());

        // `join_nics` drops empty, untrimmed, control, and slash-bearing entries.
        assert_eq!(
            join_nics(NicStrategy::Failover, &["", "   ", "a/b", "eth0\n"]),
            None
        );
        assert_eq!(
            join_nics(NicStrategy::Failover, &["", "eth0", "bad/id"]).as_deref(),
            Some("eth0")
        );
        assert_eq!(
            join_nics(NicStrategy::Balance, &["eth0", "", "a/b", "eth1"]).as_deref(),
            Some("balance/eth0/eth1")
        );

        for good in [
            "eth0",
            "{FFF4C3DC-7FD4-4931-AAEB-83B8107F9054}",
            "Ethernet 2",
            "failover/eth0",
            "failover/eth0/eth1",
            "balance/a/b/c/d/e/f",
            "random/a/b",
        ] {
            assert!(valid_nic_binding(good), "expected valid: {good:?}");
        }
        assert!(valid_single_nic("eth0"));
        assert!(!valid_single_nic("failover/eth0/eth1"));

        for bad in [
            "",
            "   ",
            " eth0 ",
            "eth0\n",
            "failover/",
            "balance/",
            "random/",
            "failover//",
            "failover//a",
            "failover/a/",
            "failover/a//b",
            "failover/ a /b",
            "failover/a/b\t",
            "failover/1/2/3/4/5/6/7",
            "unknown/a/b",
            "/eth0",
            "eth0/",
        ] {
            assert!(!valid_nic_binding(bad), "expected invalid: {bad:?}");
            assert!(!valid_single_nic(bad), "expected invalid single: {bad:?}");
        }
    }
}
