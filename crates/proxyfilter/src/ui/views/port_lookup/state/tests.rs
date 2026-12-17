//! Exercise the actual scheduler and input parsing without creating a window.
use super::{due, port_range, Family, StateFilter};
use proxyfilter_engine::connections::{PortRange, StateQuery};
use std::time::{Duration, Instant};

#[test]
fn a_single_port_is_exact_and_invalid_bounds_are_reported() {
    assert_eq!(port_range("443", "").unwrap(), PortRange::exact(Some(443)));
    assert_eq!(port_range("", "").unwrap(), PortRange::default());
    let range = port_range("80", "443").unwrap();
    assert!(range.contains(80) && range.contains(443) && !range.contains(444));
    for (start, end) in [
        ("443", "80"),
        ("0", ""),
        ("65536", ""),
        ("-3", ""),
        ("", "80"),
    ] {
        assert!(port_range(start, end).is_err());
    }
}

#[test]
fn first_snapshot_and_periodic_refresh_respect_freeze_and_in_flight_reads() {
    let now = Instant::now();
    assert!(due(false, false, false, None, now));
    for auto in [true, false] {
        assert!(!due(auto, true, false, None, now));
        assert!(!due(auto, false, true, None, now));
        assert!(!due(auto, false, false, Some(now), now));
        assert_eq!(
            due(auto, false, false, Some(now), now + Duration::from_secs(2)),
            auto
        );
    }
}

#[test]
fn state_multi_select_builds_one_query_per_choice() {
    let filter = StateFilter {
        listen: true,
        established: true,
        ..Default::default()
    };
    assert_eq!(
        filter.queries(),
        vec![StateQuery::Listen, StateQuery::Established]
    );
    assert_eq!(StateFilter::default().queries(), vec![StateQuery::Any]);
}

#[test]
fn family_labels_follow_the_current_language() {
    crate::i18n::with_locale(crate::i18n::Locale::En, || {
        assert!(Family::V4.label().contains("IPv4"));
        assert_eq!(
            Family::Both.query(),
            proxyfilter_engine::connections::AddressFamilyQuery::Both
        );
    });
}
