//! Pure Sankey model for the overview topology: applications on the left,
//! the route each flow took in the middle and the internet on the right.
//! Applications no rule routes fold into one node until it is opened.
//! Blocked flows stop at their route. Kept free of GPUI so the aggregation
//! and the vertical layout are testable.
use super::super::featured::{self, Candidate};
use std::collections::HashMap;

/// Most applications and routes drawn; the rest fold into one "other" node.
pub(super) const MAX_APPS: usize = 7;
/// Most applications drawn once "other applications" is opened.
pub(super) const MAX_APPS_OPEN: usize = 20;
pub(super) const MAX_ROUTES: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Kind {
    App,
    /// Proxy routes rotate through a few chart colours by first appearance.
    Proxy,
    Direct,
    Nic,
    Bypass,
    Block,
    Internet,
}

/// One flow as the topology needs it, already labelled by the caller.
#[derive(Debug, Clone)]
pub(super) struct FlowIn {
    pub app_key: String,
    pub app_label: String,
    pub app_icon: (String, String),
    pub route_key: String,
    pub route_label: String,
    pub route: Kind,
    /// A rule sent this flow somewhere other than straight out.
    pub ruled: bool,
    pub bytes: u64,
    /// Bytes per second over the last sample, both directions.
    pub rate: f64,
    pub conns: u64,
    pub active: u32,
}

#[derive(Debug, Clone)]
pub(super) struct Node {
    pub label: String,
    pub kind: Kind,
    pub icon: Option<(String, String)>,
    pub value: f64,
    pub bytes: u64,
    pub rate: f64,
    pub conns: u64,
    pub active: u32,
    /// The folded "other applications / other routes" bucket.
    pub other: bool,
    /// The names inside the folded applications bucket.
    pub members: Vec<String>,
    /// Path and file name behind each of `members`, for their icons.
    pub member_icons: Vec<(String, String)>,
    /// An application a rule routes.
    pub ruled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Link {
    pub from: usize,
    pub to: usize,
    pub value: f64,
}

#[derive(Debug, Default)]
pub(super) struct Graph {
    pub apps: Vec<Node>,
    pub routes: Vec<Node>,
    pub sinks: Vec<Node>,
    pub left: Vec<Link>,
    pub right: Vec<Link>,
    pub bytes: u64,
    /// Applications seen, named or folded.
    pub app_count: usize,
}

/// Fold flows into a few application and route nodes. Width follows bytes;
/// before any byte is counted it follows connection counts instead, so a
/// fresh session still draws a readable picture. `open` draws the folded
/// applications by name too; `other_apps` labels the bucket from their count.
pub(super) fn build(
    flows: &[FlowIn],
    open: bool,
    other_apps: impl Fn(usize) -> String,
    other_routes: &str,
    internet: &str,
) -> Graph {
    let bytes: u64 = flows.iter().map(|f| f.bytes).sum();
    let weight = |f: &FlowIn| {
        if bytes > 0 {
            f.bytes as f64
        } else {
            f.conns as f64
        }
    };
    let apps = candidates(flows, weight);
    let app_count = apps.len();
    let most = if open { MAX_APPS_OPEN } else { MAX_APPS };
    // The bucket needs a place of its own once anything is left out.
    let mut kept = choose(apps, open, most);
    if kept.len() < app_count && kept.len() == most {
        kept.pop();
    }
    let folded = app_count - kept.len();
    let app_of = |k: &str| kept.iter().position(|x| x == k);
    let route_of = rank(flows, |f| f.route_key.as_str(), weight, MAX_ROUTES);

    let mut graph = Graph {
        bytes,
        app_count,
        ..Graph::default()
    };
    let mut app_ix: HashMap<Option<usize>, usize> = HashMap::new();
    let mut route_ix: HashMap<(Option<usize>, bool), usize> = HashMap::new();
    let mut left: HashMap<(usize, usize), f64> = HashMap::new();
    for flow in flows {
        let w = weight(flow);
        let a_slot = app_of(flow.app_key.as_str());
        let a = *app_ix.entry(a_slot).or_insert_with(|| {
            let label = if a_slot.is_some() {
                flow.app_label.clone()
            } else {
                other_apps(folded)
            };
            let mut n = node(&label, Kind::App, a_slot.map(|_| flow.app_icon.clone()));
            n.other = a_slot.is_none();
            graph.apps.push(n);
            graph.apps.len() - 1
        });
        let r_slot = route_of(flow.route_key.as_str());
        // Keep overflowed blocked flows separate from reachable "Other routes"
        // so blocked traffic never inherits a reachable kind or vice versa.
        let blocked_overflow = r_slot.is_none() && flow.route == Kind::Block;
        let r = *route_ix
            .entry((r_slot, blocked_overflow))
            .or_insert_with(|| {
                let label = if r_slot.is_some() {
                    &flow.route_label
                } else {
                    other_routes
                };
                let kind = if r_slot.is_some() {
                    flow.route
                } else if blocked_overflow {
                    Kind::Block
                } else {
                    Kind::Direct
                };
                let mut n = node(label, kind, None);
                n.other = r_slot.is_none();
                graph.routes.push(n);
                graph.routes.len() - 1
            });
        for n in [&mut graph.apps[a], &mut graph.routes[r]] {
            n.value += w;
            n.bytes += flow.bytes;
            n.rate += flow.rate;
            n.conns += flow.conns;
            n.active += flow.active;
        }
        let app = &mut graph.apps[a];
        if app.other {
            if !app.members.contains(&flow.app_label) {
                app.members.push(flow.app_label.clone());
                app.member_icons.push(flow.app_icon.clone());
            }
        } else {
            app.ruled |= flow.ruled;
        }
        *left.entry((a, r)).or_default() += w;
    }
    sort_nodes(&mut graph.apps, &mut left, true);
    sort_nodes(&mut graph.routes, &mut left, false);
    graph.left = links(left);

    let mut right: HashMap<(usize, usize), f64> = HashMap::new();
    for (r, route) in graph.routes.iter().enumerate() {
        if route.kind == Kind::Block {
            continue;
        }
        if graph.sinks.is_empty() {
            graph.sinks.push(node(internet, Kind::Internet, None));
        }
        let sink = &mut graph.sinks[0];
        sink.value += route.value;
        sink.bytes += route.bytes;
        sink.rate += route.rate;
        sink.conns += route.conns;
        sink.active += route.active;
        *right.entry((r, 0)).or_default() += route.value;
    }
    graph.right = links(right);
    graph
}

fn node(label: &str, kind: Kind, icon: Option<(String, String)>) -> Node {
    Node {
        label: label.to_owned(),
        kind,
        icon,
        value: 0.0,
        bytes: 0,
        rate: 0.0,
        conns: 0,
        active: 0,
        other: false,
        members: Vec::new(),
        member_icons: Vec::new(),
        ruled: false,
    }
}

/// Each application once, with its weight and whether a rule routes it.
fn candidates(flows: &[FlowIn], weight: impl Fn(&FlowIn) -> f64) -> Vec<Candidate<String>> {
    let mut apps: Vec<Candidate<String>> = Vec::new();
    for f in flows {
        match apps.iter_mut().find(|app| app.key == f.app_key) {
            Some(app) => {
                app.weight += weight(f);
                app.ruled |= f.ruled;
            }
            None => apps.push(Candidate {
                key: f.app_key.clone(),
                weight: weight(f),
                ruled: f.ruled,
            }),
        }
    }
    apps
}

/// The applications drawn by name, at most `most`.
fn choose(apps: Vec<Candidate<String>>, open: bool, most: usize) -> Vec<String> {
    if open {
        featured::all(apps, most)
    } else {
        featured::named(apps, most)
    }
}

/// Map each key to its rank when it is among the `limit - 1` heaviest (or
/// all keys fit), otherwise to `None` (the "other" bucket).
fn rank<'a>(
    flows: &'a [FlowIn],
    key: impl Fn(&'a FlowIn) -> &'a str,
    weight: impl Fn(&FlowIn) -> f64,
    limit: usize,
) -> impl Fn(&str) -> Option<usize> + 'a {
    let mut totals: Vec<(&str, f64)> = Vec::new();
    for f in flows {
        match totals.iter_mut().find(|(k, _)| *k == key(f)) {
            Some((_, v)) => *v += weight(f),
            None => totals.push((key(f), weight(f))),
        }
    }
    totals.sort_by(|a, b| b.1.total_cmp(&a.1));
    let keep = if totals.len() > limit {
        limit - 1
    } else {
        totals.len()
    };
    let kept: Vec<String> = totals
        .iter()
        .take(keep)
        .map(|(k, _)| (*k).to_owned())
        .collect();
    move |k| kept.iter().position(|x| x == k)
}

/// Ruled applications first, then heaviest (the "other" bucket always last),
/// remapping link ends.
fn sort_nodes(nodes: &mut Vec<Node>, links: &mut HashMap<(usize, usize), f64>, from_side: bool) {
    let mut order: Vec<usize> = (0..nodes.len()).collect();
    order.sort_by(|&a, &b| {
        nodes[a]
            .other
            .cmp(&nodes[b].other)
            .then(nodes[b].ruled.cmp(&nodes[a].ruled))
            .then(nodes[b].value.total_cmp(&nodes[a].value))
    });
    let mut new_of = vec![0; nodes.len()];
    for (new, &old) in order.iter().enumerate() {
        new_of[old] = new;
    }
    let old = std::mem::take(nodes);
    let mut slots: Vec<Option<Node>> = old.into_iter().map(Some).collect();
    *nodes = order
        .iter()
        .map(|&i| slots[i].take().expect("each node once"))
        .collect();
    *links = links
        .drain()
        .map(|((a, r), v)| {
            if from_side {
                ((new_of[a], r), v)
            } else {
                ((a, new_of[r]), v)
            }
        })
        .collect();
}

fn links(map: HashMap<(usize, usize), f64>) -> Vec<Link> {
    let mut out: Vec<Link> = map
        .into_iter()
        .map(|((from, to), value)| Link { from, to, value })
        .collect();
    out.sort_by_key(|l| (l.from, l.to));
    out
}

/// Place `n` rows of `row` pixels, spaced by `gap` and centred in `height`,
/// so a short column sits level with the middle of a long one. Returns
/// `(top, height)` per row.
pub(super) fn rows(n: usize, height: f32, row: f32, gap: f32) -> Vec<(f32, f32)> {
    let used = n as f32 * row + n.saturating_sub(1) as f32 * gap;
    let start = ((height - used) / 2.0).max(0.0);
    (0..n)
        .map(|i| (start + i as f32 * (row + gap), row))
        .collect()
}

/// Shrink each slot by `inset` at the top and bottom, so ribbons meet a
/// node inside its rounded box instead of at its corners.
pub(super) fn inset(slots: &[(f32, f32)], inset: f32) -> Vec<(f32, f32)> {
    slots
        .iter()
        .map(|&(top, h)| {
            let pad = inset.min(h / 4.0);
            (top + pad, h - pad * 2.0)
        })
        .collect()
}

/// A ribbon's vertical extent at both ends, `(top, bottom)` in column space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Band {
    pub from: (f32, f32),
    pub to: (f32, f32),
    pub link: usize,
}

impl Band {
    /// Widen a band to at least `min` pixels at each end, about its middle.
    pub(super) fn thick(self, min: f32) -> Self {
        let grow = |(top, bottom): (f32, f32)| {
            let pad = ((min - (bottom - top)) / 2.0).max(0.0);
            (top - pad, bottom + pad)
        };
        Self {
            from: grow(self.from),
            to: grow(self.to),
            ..self
        }
    }
}

/// Split each node's slot among its links by value, so ribbons leave and
/// arrive stacked without crossing inside a node. Every node is the same
/// height; the split shows each link's share of that node.
pub(super) fn bands(
    links: &[Link],
    from: (&[Node], &[(f32, f32)]),
    to: (&[Node], &[(f32, f32)]),
) -> Vec<Band> {
    let mut out_off = vec![0.0f32; from.0.len()];
    let mut in_off = vec![0.0f32; to.0.len()];
    let mut by_target: Vec<usize> = (0..links.len()).collect();
    by_target.sort_by_key(|&i| (links[i].to, links[i].from));
    let mut arrive = vec![(0.0, 0.0); links.len()];
    for &i in &by_target {
        let l = links[i];
        let (top, h) = to.1[l.to];
        let part = share(l.value, to.0[l.to].value) * h;
        arrive[i] = (top + in_off[l.to], top + in_off[l.to] + part);
        in_off[l.to] += part;
    }
    links
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let (top, h) = from.1[l.from];
            let part = share(l.value, from.0[l.from].value) * h;
            let leave = (top + out_off[l.from], top + out_off[l.from] + part);
            out_off[l.from] += part;
            Band {
                from: leave,
                to: arrive[i],
                link: i,
            }
        })
        .collect()
}

fn share(part: f64, whole: f64) -> f32 {
    if whole > 0.0 {
        (part / whole).clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}

#[cfg(test)]
#[path = "graph_tests.rs"]
mod tests;
