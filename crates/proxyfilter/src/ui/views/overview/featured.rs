//! Which applications the overview names. One that a rule sends to a proxy or
//! an adapter, or blocks, is named. The ones going straight out, and the
//! negligible ones, fold into "other apps", which opens on a click.
use proxyfilter_core::{RouteFlowSummary, RuleSource};

/// Below this share of the busiest application's traffic one is negligible,
/// when no rule routes any of them.
const SMALL: f64 = 0.01;

/// The identity the usage ledger files an application under.
pub(super) fn app_id<'a>(name: &'a str, path: &'a str) -> &'a str {
    if path.is_empty() {
        name
    } else {
        path
    }
}

/// Whether a rule took this path anywhere other than straight out. The merged
/// overflow path names no application and never counts.
pub(super) fn by_rule(flow: &RouteFlowSummary) -> bool {
    if flow.process_name.is_empty() && flow.process_path.is_empty() {
        return false;
    }
    match flow.route_kind.as_str() {
        "proxy" | "direct_nic" => true,
        "block" => flow.rule_source == RuleSource::User,
        _ => false,
    }
}

/// One application competing for a place by name.
pub(super) struct Candidate<K> {
    pub key: K,
    pub weight: f64,
    pub ruled: bool,
}

/// The applications to name, busiest first, at most `limit`: the ones a rule
/// routes, or, when there are none, every one that is not negligible.
pub(super) fn named<K>(mut apps: Vec<Candidate<K>>, limit: usize) -> Vec<K> {
    let any_ruled = apps.iter().any(|app| app.ruled);
    let top = apps.iter().map(|app| app.weight).fold(0.0, f64::max);
    apps.retain(|app| {
        if any_ruled {
            app.ruled
        } else {
            app.weight >= top * SMALL
        }
    });
    apps.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    apps.into_iter().take(limit).map(|app| app.key).collect()
}

/// Every application, ruled ones first and then the busiest: the order of
/// the opened view.
pub(super) fn all<K>(mut apps: Vec<Candidate<K>>, limit: usize) -> Vec<K> {
    apps.sort_by(|a, b| b.ruled.cmp(&a.ruled).then(b.weight.total_cmp(&a.weight)));
    apps.into_iter().take(limit).map(|app| app.key).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apps(list: &[(&'static str, f64, bool)]) -> Vec<Candidate<&'static str>> {
        list.iter()
            .map(|&(key, weight, ruled)| Candidate { key, weight, ruled })
            .collect()
    }

    #[test]
    fn ruled_applications_are_named_and_straight_ones_fold_however_busy() {
        let list = [
            ("download", 900.0, false),
            ("curl", 1.0, true),
            ("browser", 500.0, true),
        ];
        assert_eq!(named(apps(&list), 5), ["browser", "curl"]);
        assert_eq!(all(apps(&list), 5), ["browser", "curl", "download"]);
    }

    #[test]
    fn without_a_routing_rule_only_negligible_applications_fold() {
        let list = [
            ("editor", 11.0, false),
            ("browser", 271_000.0, false),
            ("sync", 3_000.0, false),
        ];
        assert_eq!(named(apps(&list), 5), ["browser", "sync"]);
        assert_eq!(named(apps(&list), 1), ["browser"]);
    }

    #[test]
    fn only_a_rule_counts_as_routing() {
        let mut flow = RouteFlowSummary {
            process_name: "app".into(),
            process_path: String::new(),
            rule_name: String::new(),
            rule_source: RuleSource::User,
            action_label: String::new(),
            route_kind: "direct".into(),
            route_target: String::new(),
            active_conns: 0,
            total_conns: 1,
            up_bytes: 0,
            down_bytes: 0,
        };
        for (kind, ruled) in [
            ("direct", false),
            ("bypass", false),
            ("proxy", true),
            ("direct_nic", true),
            ("block", true),
        ] {
            flow.route_kind = kind.into();
            assert_eq!(by_rule(&flow), ruled, "{kind}");
        }
        flow.rule_source = RuleSource::Default;
        assert!(!by_rule(&flow), "a default block is not a choice about it");
        flow.route_kind = "proxy".into();
        flow.process_name.clear();
        assert!(!by_rule(&flow), "the merged path names nobody");
    }
}
