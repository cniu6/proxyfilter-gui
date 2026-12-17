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
fn both_sides_search_and_local_inspection_keep_distinct_semantics() {
    use super::{model::SortColumn, query::Filter, Direction};
    use proxyfilter_core::TransportProtocol;
    use proxyfilter_engine::{ConnectionTable, SocketState, SystemConnection};
    let item = SystemConnection {
        local: "127.0.0.1:18443".parse().unwrap(),
        remote: Some("127.0.0.2:443".parse().unwrap()),
        protocol: TransportProtocol::Tcp,
        state: Some(SocketState::Established),
        pid: 443,
        process: "Browser.exe".into(),
    };
    let table = ConnectionTable {
        items: vec![item.clone(), item],
        ..Default::default()
    };
    let mut filter = Filter {
        text: ":443".into(),
        tcp: true,
        udp: true,
        side: Direction::Both,
        family: Family::Both,
        states: StateFilter::default(),
        sort: SortColumn::Local,
        desc: false,
    };
    assert_eq!(filter.apply(&table).unwrap().len(), 1);
    filter.side = Direction::Local;
    assert!(filter.apply(&table).unwrap().is_empty());
    filter.text = "443".into();
    assert_eq!(filter.apply(&table).unwrap().len(), 1);
    filter.side = Direction::Both;
    filter.text = "127.0.0.1 :443".into();
    assert!(filter.apply(&table).unwrap().is_empty());
    filter.text = "browser tcp 127.0.0.2 :443".into();
    assert_eq!(filter.apply(&table).unwrap().len(), 1);
    filter.states.listen = true;
    assert!(filter.apply(&table).unwrap().is_empty());
    filter.tcp = false;
    filter.udp = false;
    assert!(filter.apply(&table).is_err());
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
