use super::*;

fn flow(app: &str, route: &str, kind: Kind, bytes: u64) -> FlowIn {
    FlowIn {
        app_key: app.into(),
        app_label: app.into(),
        app_icon: (String::new(), app.into()),
        route_key: route.into(),
        route_label: route.into(),
        route: kind,
        ruled: false,
        bytes,
        rate: bytes as f64 / 2.0,
        conns: 1,
        active: 0,
    }
}

fn graph_of(flows: &[FlowIn], open: bool) -> Graph {
    let other = |_| "other-apps".to_owned();
    build(flows, open, other, "other-routes", "internet")
}

fn graph(flows: &[FlowIn]) -> Graph {
    graph_of(flows, false)
}

fn ruled(mut flow: FlowIn) -> FlowIn {
    flow.ruled = true;
    flow
}

#[test]
fn only_routed_applications_are_named_until_the_rest_is_opened() {
    let flows = [
        ruled(flow("browser", "node", Kind::Proxy, 500)),
        flow("download", "direct", Kind::Direct, 900),
        flow("updater", "direct", Kind::Direct, 5),
        ruled(flow("curl", "node", Kind::Proxy, 1)),
    ];
    let labels = |g: &Graph| -> Vec<String> { g.apps.iter().map(|n| n.label.clone()).collect() };
    let folded = graph(&flows);
    assert_eq!(labels(&folded), ["browser", "curl", "other-apps"]);
    assert_eq!(folded.apps[2].members, ["download", "updater"]);
    assert_eq!(folded.apps[2].member_icons.len(), 2);
    assert_eq!((folded.app_count, folded.apps[2].bytes), (4, 905));
    let open = graph_of(&flows, true);
    assert_eq!(labels(&open), ["browser", "curl", "download", "updater"]);
    assert!(open.apps.iter().all(|n| !n.other));
}

#[test]
fn flows_fold_into_columns_with_matching_totals() {
    let g = graph(&[
        ruled(flow("chrome", "proxy-a", Kind::Proxy, 300)),
        flow("chrome", "direct", Kind::Direct, 100),
        ruled(flow("steam", "direct", Kind::Direct, 600)),
        ruled(flow("ads", "block", Kind::Block, 0)),
    ]);
    assert_eq!(
        g.apps.iter().map(|n| n.label.as_str()).collect::<Vec<_>>(),
        ["steam", "chrome", "ads"]
    );
    assert_eq!(g.routes[0].label, "direct");
    assert_eq!(g.bytes, 1000);
    let left: f64 = g.left.iter().map(|l| l.value).sum();
    let right: f64 = g.right.iter().map(|l| l.value).sum();
    assert_eq!((left, right), (1000.0, 1000.0));
    // Blocked flows end at their route; only the internet is a sink.
    assert_eq!(
        g.sinks.iter().map(|s| s.kind).collect::<Vec<_>>(),
        [Kind::Internet]
    );
    assert!(g.right.iter().all(|l| g.routes[l.from].kind != Kind::Block));
    for l in &g.left {
        assert!(l.from < g.apps.len() && l.to < g.routes.len());
    }
}

#[test]
fn connection_counts_drive_widths_before_any_byte_is_counted() {
    let g = graph(&[
        flow("a", "direct", Kind::Direct, 0),
        flow("b", "direct", Kind::Direct, 0),
    ]);
    assert_eq!(g.apps.iter().map(|n| n.value).sum::<f64>(), 2.0);
    assert_eq!(g.routes.len(), 1);
}

#[test]
fn long_tails_fold_into_a_last_other_node() {
    let flows: Vec<_> = (0..12)
        .map(|i| flow(&format!("app{i}"), &format!("r{i}"), Kind::Proxy, 100 + i))
        .collect();
    let g = graph(&flows);
    assert_eq!((g.apps.len(), g.routes.len()), (MAX_APPS, MAX_ROUTES));
    assert!(g.apps.last().unwrap().other && g.apps.last().unwrap().label == "other-apps");
    assert!(g.routes.last().unwrap().other);
    assert!(g.apps[..MAX_APPS - 1].iter().all(|n| !n.other));
    assert_eq!(g.apps.iter().map(|n| n.bytes).sum::<u64>(), g.bytes);
}

#[test]
fn rows_are_even_and_centred() {
    let slots = rows(3, 200.0, 30.0, 10.0);
    assert_eq!(slots, vec![(45.0, 30.0), (85.0, 30.0), (125.0, 30.0)]);
    assert_eq!(rows(1, 30.0, 30.0, 10.0), vec![(0.0, 30.0)]);
    assert!(rows(0, 100.0, 30.0, 10.0).is_empty());
    assert_eq!(inset(&[(10.0, 30.0)], 5.0), vec![(15.0, 20.0)]);
    let hair = Band {
        from: (10.0, 10.0),
        to: (4.0, 8.0),
        link: 0,
    }
    .thick(2.0);
    assert_eq!((hair.from, hair.to), ((9.0, 11.0), (4.0, 8.0)));
}

#[test]
fn bands_split_each_node_by_link_value() {
    let g = graph(&[
        flow("a", "x", Kind::Direct, 30),
        flow("a", "y", Kind::Direct, 10),
        flow("b", "x", Kind::Direct, 60),
    ]);
    let app_slots = rows(g.apps.len(), 100.0, 40.0, 20.0);
    let route_slots = rows(g.routes.len(), 100.0, 40.0, 20.0);
    let bands = bands(&g.left, (&g.apps, &app_slots), (&g.routes, &route_slots));
    // Each node's whole height is used once, without overlap.
    let leave: f32 = bands.iter().map(|b| b.from.1 - b.from.0).sum();
    let arrive: f32 = bands.iter().map(|b| b.to.1 - b.to.0).sum();
    assert!((leave - 80.0).abs() < 0.01 && (arrive - 80.0).abs() < 0.01);
    // "a" sends three quarters of its bytes to "x".
    let a = g.apps.iter().position(|n| n.label == "a").unwrap();
    let x = g.routes.iter().position(|n| n.label == "x").unwrap();
    let ax = bands
        .iter()
        .find(|b| g.left[b.link].from == a && g.left[b.link].to == x)
        .unwrap();
    assert!((ax.from.1 - ax.from.0 - 30.0).abs() < 0.01);
}
