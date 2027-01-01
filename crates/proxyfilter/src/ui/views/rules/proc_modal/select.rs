//! What is ticked, and the pure list filters behind each tab.
//!
//! A tick belongs to one program file: the same program shows as ticked in
//! every tab. Two files of one name in different folders are two ticks, and the
//! rule then names each by its full path, so both stay visible after saving.
use proxyfilter_core::TransportProtocol;
use proxyfilter_engine::{AppPortEntry, AppProcessSnapshot, ProcessNode, RunningProcessInfo};
use std::collections::{BTreeSet, HashMap, HashSet};

/// One program the user can put into a rule.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(in crate::ui) struct Program {
    pub name: String,
    /// Empty when the system does not tell where the executable is.
    pub path: String,
    /// Names that come along, such as the helpers inside a macOS bundle.
    pub extra: Vec<String>,
}

impl Program {
    pub(in crate::ui) fn new(name: impl Into<String>, path: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            path: path.into(),
            extra: Vec::new(),
        }
    }

    /// Whether `needle` (lower case) is in the file name or the friendly one.
    pub(super) fn named(&self, needle: &str) -> bool {
        self.name.to_lowercase().contains(needle)
            || crate::ui::app_names::friendly(&self.path)
                .is_some_and(|name| name.to_lowercase().contains(needle))
    }

    pub(super) fn key(&self) -> String {
        self.name.to_lowercase()
    }

    /// Whether both stand for one program file, comparing as rules do (no case,
    /// either slash). A tab that does not know the path means any of that name.
    pub(super) fn same(&self, other: &Program) -> bool {
        self.key() == other.key()
            && (self.path.is_empty()
                || other.path.is_empty()
                || folded(&self.path) == folded(&other.path))
    }

    /// Whether a rule can name it; see `pickers::usable_name`.
    pub(in crate::ui) fn usable(&self) -> bool {
        super::super::pickers::usable_name(&self.name)
    }
}

fn folded(path: &str) -> String {
    path.to_lowercase().replace('\\', "/")
}

/// Whether a rule can spell this path out without it reading as a wildcard.
fn usable_path(path: &str) -> bool {
    path.contains(['/', '\\'])
        && path.trim() == path
        && !path.contains(['*', '?', '\u{fffd}'])
        && !path.chars().any(char::is_control)
}

/// The ticked programs in the order they were ticked.
#[derive(Debug, Default)]
pub(in crate::ui) struct Ticks {
    items: Vec<Program>,
    anchor: Option<Program>,
}

impl Ticks {
    pub(super) fn has(&self, program: &Program) -> bool {
        self.items.iter().any(|p| p.same(program))
    }

    pub(super) fn add(&mut self, program: Program) {
        if program.usable() && !self.has(&program) {
            self.items.push(program);
        }
    }

    pub(super) fn remove(&mut self, program: &Program) {
        self.items.retain(|p| !p.same(program));
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(super) fn items(&self) -> &[Program] {
        &self.items
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.items.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// A click toggles one row; Shift-click ticks everything from the last
    /// clicked row to this one, in the order on screen.
    pub(super) fn click(&mut self, program: &Program, shift: bool, visible: &[Program]) {
        let place = |wanted: &Program| visible.iter().position(|p| p.same(wanted));
        let range = self
            .anchor
            .as_ref()
            .filter(|_| shift)
            .and_then(|anchor| Some((place(anchor)?, place(program)?)));
        match range {
            Some((a, b)) => {
                for program in &visible[a.min(b)..=a.max(b)] {
                    self.add(program.clone());
                }
            }
            None if self.has(program) => self.remove(program),
            None => self.add(program.clone()),
        }
        self.anchor = Some(program.clone());
    }

    /// Every program condition a rule needs, each once: the file name, or the
    /// full paths when several ticked files share that name.
    pub(super) fn conditions(&self) -> Vec<String> {
        let mut shared: HashMap<String, usize> = HashMap::new();
        for item in &self.items {
            *shared.entry(item.key()).or_default() += 1;
        }
        let mut seen = HashSet::new();
        let mut terms = Vec::new();
        for item in &self.items {
            let by_path = shared[&item.key()] > 1 && usable_path(&item.path);
            let own = if by_path { &item.path } else { &item.name };
            for (term, is_path) in
                std::iter::once((own, by_path)).chain(item.extra.iter().map(|name| (name, false)))
            {
                if (is_path || super::super::pickers::usable_name(term))
                    && seen.insert(folded(term))
                {
                    terms.push(term.clone());
                }
            }
        }
        terms
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::ui) enum ProcQuickFilter {
    #[default]
    All,
    Traffic,
    ActivePorts,
}

pub(super) fn filtered_items<'a>(
    items: &'a [AppProcessSnapshot],
    query: &str,
    filter: ProcQuickFilter,
) -> Vec<&'a AppProcessSnapshot> {
    let q = query.trim().to_lowercase();
    items
        .iter()
        .filter(|item| match filter {
            ProcQuickFilter::All => true,
            ProcQuickFilter::Traffic => item.total_bps() > 0 || item.total_bytes() > 0,
            ProcQuickFilter::ActivePorts => !item.ports.is_empty() || item.socket_count > 0,
        })
        .filter(|item| {
            q.is_empty()
                || Program::new(item.name.as_str(), item.path.as_str()).named(&q)
                || item.path.to_lowercase().contains(&q)
                || item
                    .interfaces
                    .iter()
                    .any(|nic| nic.to_lowercase().contains(&q))
                || item.pids.iter().any(|pid| pid.to_string().contains(&q))
                || item
                    .ports
                    .iter()
                    .any(|port| port.port.to_string().contains(&q))
        })
        .collect()
}

/// The columns of the running list that sort.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum ProcSort {
    Program,
    Path,
    Traffic,
    Pid,
}

impl ProcSort {
    /// Traffic reads busiest first; the rest from the top of the alphabet.
    pub(super) fn starts_descending(self) -> bool {
        self == Self::Traffic
    }

    /// A header click: that column its natural way, then reversed, then back
    /// to the order of the reading.
    pub(super) fn click(now: Option<(Self, bool)>, column: Self) -> Option<(Self, bool)> {
        match now {
            Some((at, desc)) if at == column => {
                (desc == column.starts_descending()).then_some((column, !desc))
            }
            _ => Some((column, column.starts_descending())),
        }
    }
}

/// Order the rows by a column; `None` keeps the busiest-first reading.
pub(super) fn sort_items(items: &mut [&AppProcessSnapshot], sort: Option<(ProcSort, bool)>) {
    let Some((column, desc)) = sort else {
        return;
    };
    let title =
        |i: &AppProcessSnapshot| crate::ui::app_names::title(&i.path, &i.name).to_lowercase();
    match column {
        ProcSort::Program => items.sort_by_cached_key(|i| title(i)),
        ProcSort::Path => items.sort_by_cached_key(|i| i.path.to_lowercase()),
        ProcSort::Traffic => items.sort_by_key(|i| (i.total_bps(), i.total_bytes())),
        ProcSort::Pid => items.sort_by_key(|i| i.pids.first().copied()),
    }
    if desc {
        items.reverse();
    }
}

/// The reading keeps one process per program file. Its sockets may belong to
/// another of them, such as a browser's network service, so all are added back.
pub(super) fn every_process(
    mut running: Vec<RunningProcessInfo>,
    nodes: &[ProcessNode],
) -> Vec<RunningProcessInfo> {
    let files: HashMap<String, usize> = running
        .iter()
        .enumerate()
        .map(|(at, p)| (folded(&p.path), at))
        .collect();
    let others: Vec<RunningProcessInfo> = nodes
        .iter()
        .filter(|node| !node.path.is_empty())
        .filter_map(|node| {
            let listed = &running[*files.get(&folded(&node.path))?];
            (listed.pid != node.pid).then(|| RunningProcessInfo {
                pid: node.pid,
                ..listed.clone()
            })
        })
        .collect();
    running.extend(others);
    running
}

pub(super) fn format_ports(ports: &[AppPortEntry]) -> String {
    let one = |entry: &AppPortEntry| {
        let proto = match entry.protocol {
            TransportProtocol::Tcp => "TCP",
            TransportProtocol::Udp => "UDP",
            TransportProtocol::Any => "ANY",
            TransportProtocol::Quic => "QUIC",
            TransportProtocol::Icmp => "ICMP",
        };
        let listening = if entry.is_listen { "*" } else { "" };
        format!("{proto}:{}{listening}", entry.port)
    };
    let shown: Vec<String> = ports.iter().take(2).map(one).collect();
    match ports.len() {
        0 => "—".to_owned(),
        1 | 2 => shown.join(", "),
        more => format!("{} (+{})", shown.join(", "), more - 2),
    }
}

/// Destination ports the ticked programs were using, as `;`-separated terms.
/// Listening ports only stand in when a program had no connection open.
pub(super) fn ports_of(items: &[AppProcessSnapshot], ticks: &Ticks) -> String {
    let wanted: HashSet<String> = ticks
        .items()
        .iter()
        .flat_map(|p| &p.extra)
        .map(|n| n.to_lowercase())
        .collect();
    let mut remote = BTreeSet::new();
    let mut any = BTreeSet::new();
    for item in items.iter().filter(|item| {
        ticks.has(&Program::new(item.name.as_str(), item.path.as_str()))
            || wanted.contains(&item.name.to_lowercase())
    }) {
        for entry in &item.ports {
            if !entry.is_listen {
                remote.insert(entry.port);
            }
            any.insert(entry.port);
        }
    }
    let chosen = if remote.is_empty() { &any } else { &remote };
    chosen
        .iter()
        .take(20)
        .map(u16::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}

fn seed_name(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [only] => only.clone(),
        [first, second] => format!("{first} / {second}"),
        [first, rest @ ..] => format!("{first} (+{})", rest.len()),
    }
}

/// The name a new rule starts with: the picked programs without their `.exe`,
/// or the picked hosts when no program was picked. Matching keeps the full name.
pub(super) fn rule_name(programs: &[String], hosts: &[String]) -> String {
    if programs.is_empty() {
        return seed_name(hosts);
    }
    let mut seen = HashSet::new();
    let short: Vec<String> = programs
        .iter()
        .map(|term| without_exe(term.rsplit(['/', '\\']).next().unwrap_or(term)))
        .filter(|name| seen.insert(name.to_lowercase()))
        .map(str::to_owned)
        .collect();
    seed_name(&short)
}

fn without_exe(name: &str) -> &str {
    match name.len().checked_sub(4) {
        Some(at)
            if at > 0 && name.is_char_boundary(at) && name[at..].eq_ignore_ascii_case(".exe") =>
        {
            &name[..at]
        }
        _ => name,
    }
}

/// The folder part of a path in either separator style, lower-cased.
pub(super) fn folder_of(path: &str) -> Option<String> {
    let path = path.replace('\\', "/").to_lowercase();
    let (folder, _) = path.rsplit_once('/')?;
    Some(folder.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(name: &str, down_bps: u64, ports: Vec<AppPortEntry>) -> AppProcessSnapshot {
        AppProcessSnapshot {
            name: name.into(),
            path: format!(r"C:\Apps\{name}"),
            pids: vec![100],
            proxy_core: false,
            down_bps,
            up_bps: 0,
            down_bytes: 0,
            up_bytes: 0,
            socket_count: ports.len(),
            ports,
            interfaces: vec!["Ethernet".into()],
        }
    }

    fn port(port: u16, is_listen: bool) -> AppPortEntry {
        AppPortEntry {
            protocol: TransportProtocol::Tcp,
            port,
            is_listen,
        }
    }

    fn list(names: &[&str]) -> Vec<Program> {
        names.iter().map(|n| Program::new(*n, "")).collect()
    }

    fn ticked(ticks: &Ticks) -> Vec<&str> {
        ticks.items().iter().map(|p| p.name.as_str()).collect()
    }

    #[::core::prelude::v1::test]
    fn a_new_rule_is_named_after_its_programs_without_exe() {
        let named = |programs: &[&str], hosts: &[&str]| {
            let owned = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
            rule_name(&owned(programs), &owned(hosts))
        };
        assert_eq!(named(&["Gemini.exe"], &[]), "Gemini");
        assert_eq!(named(&["Weixin.EXE", "helper.exe"], &[]), "Weixin / helper");
        assert_eq!(named(&["a.exe", "b.exe", "c.exe"], &[]), "a (+2)");
        // Only the ending goes; other names stay as they are.
        assert_eq!(named(&["firefox"], &[]), "firefox");
        assert_eq!(named(&["setup.exe.bak"], &[]), "setup.exe.bak");
        assert_eq!(named(&[".exe"], &[]), ".exe");
        assert_eq!(named(&["微信.exe"], &[]), "微信");
        assert_eq!(named(&["程序"], &[]), "程序");
        assert_eq!(named(&[], &["example.com"]), "example.com");
    }

    #[::core::prelude::v1::test]
    fn two_files_of_one_name_both_stay_and_are_named_by_path() {
        let app = Program::new("Devin.exe", r"C:\Programs\Devin\Devin.exe");
        let tool = Program::new("devin.exe", r"C:\Programs\devin\bin\devin.exe");
        let mut ticks = Ticks::default();
        ticks.add(app.clone());
        ticks.add(tool.clone());
        assert_eq!(ticks.len(), 2);
        let terms = ticks.conditions();
        assert_eq!(terms, [app.path.clone(), tool.path.clone()]);
        assert_eq!(rule_name(&terms, &[]), "Devin");

        // Unticking one leaves the other, which the bare name can say again.
        ticks.click(&app, false, &[app.clone(), tool.clone()]);
        assert!(!ticks.has(&app) && ticks.has(&tool));
        assert_eq!(ticks.conditions(), ["devin.exe"]);
    }

    #[::core::prelude::v1::test]
    fn one_file_seen_by_several_tabs_counts_once() {
        let mut ticks = Ticks::default();
        ticks.add(Program::new("Devin.exe", r"C:\Programs\Devin\Devin.exe"));
        ticks.add(Program::new("devin.exe", "c:/programs/devin/devin.exe"));
        // A tab without the path means the program of that name.
        ticks.add(Program::new("DEVIN.EXE", ""));
        assert_eq!(ticks.len(), 1);
        assert_eq!(ticks.conditions(), ["Devin.exe"]);
    }

    #[::core::prelude::v1::test]
    fn shift_click_ticks_the_range_in_both_directions() {
        let rows = list(&["a", "b", "c", "d"]);
        let mut ticks = Ticks::default();
        ticks.click(&rows[1], false, &rows);
        ticks.click(&rows[3], true, &rows);
        assert_eq!(ticked(&ticks), ["b", "c", "d"]);

        ticks.clear();
        ticks.click(&rows[3], false, &rows);
        ticks.click(&rows[0], true, &rows);
        assert_eq!(ticks.len(), 4);
        // Without Shift the same row toggles off again.
        ticks.click(&rows[0], false, &rows);
        assert_eq!(ticks.len(), 3);
    }

    #[::core::prelude::v1::test]
    fn a_shift_click_after_changing_tabs_only_toggles_its_own_row() {
        let mut ticks = Ticks::default();
        let first = list(&["a", "b"]);
        ticks.click(&first[0], false, &first);
        let other = list(&["x", "y"]);
        ticks.click(&other[1], true, &other);
        assert_eq!(ticked(&ticks), ["a", "y"]);
    }

    #[::core::prelude::v1::test]
    fn a_name_no_rule_can_hold_is_never_ticked() {
        let mut ticks = Ticks::default();
        ticks.add(Program::new("Chrome.exe", r"C:\a\Chrome.exe"));
        ticks.add(Program::new("bad;name", ""));
        assert_eq!(ticks.len(), 1);
    }

    #[::core::prelude::v1::test]
    fn a_bundle_brings_its_helpers_into_the_rule() {
        let mut ticks = Ticks::default();
        ticks.add(Program {
            extra: vec!["Demo Helper".into(), "demo".into()],
            ..Program::new("Demo", "/Applications/Demo.app")
        });
        ticks.add(Program::new("Demo Helper", ""));
        assert_eq!(ticks.conditions(), ["Demo", "Demo Helper"]);
    }

    #[::core::prelude::v1::test]
    fn quick_filters_narrow_to_traffic_and_active_ports() {
        let items = vec![
            snap("chrome.exe", 1200, vec![port(443, false)]),
            snap("server.exe", 0, vec![port(8080, true)]),
            snap("idle.exe", 0, vec![]),
        ];
        let count = |query, filter| filtered_items(&items, query, filter).len();
        assert_eq!(count("", ProcQuickFilter::All), 3);
        assert_eq!(count("", ProcQuickFilter::Traffic), 1);
        assert_eq!(count("", ProcQuickFilter::ActivePorts), 2);
        assert_eq!(count("8080", ProcQuickFilter::ActivePorts), 1);
        assert_eq!(count(r"c:\apps", ProcQuickFilter::All), 3);
    }

    #[::core::prelude::v1::test]
    fn a_header_click_sorts_reverses_and_lets_go() {
        let first = ProcSort::click(None, ProcSort::Traffic);
        assert_eq!(first, Some((ProcSort::Traffic, true)));
        let second = ProcSort::click(first, ProcSort::Traffic);
        assert_eq!(second, Some((ProcSort::Traffic, false)));
        assert_eq!(ProcSort::click(second, ProcSort::Traffic), None);
        assert_eq!(
            ProcSort::click(first, ProcSort::Program),
            Some((ProcSort::Program, false))
        );

        let items = [snap("b.exe", 5, vec![]), snap("a.exe", 9, vec![])];
        let order = |sort| -> Vec<String> {
            let mut rows: Vec<_> = items.iter().collect();
            sort_items(&mut rows, sort);
            rows.iter().map(|i| i.name.clone()).collect()
        };
        assert_eq!(order(None), ["b.exe", "a.exe"]);
        assert_eq!(order(Some((ProcSort::Program, false))), ["a.exe", "b.exe"]);
        assert_eq!(order(Some((ProcSort::Traffic, true))), ["a.exe", "b.exe"]);
    }

    #[::core::prelude::v1::test]
    fn ports_prefer_destinations_over_listeners() {
        let items = vec![
            snap("chrome.exe", 1200, vec![port(8080, true), port(443, false)]),
            snap("server.exe", 0, vec![port(9000, true)]),
        ];
        let mut ticks = Ticks::default();
        ticks.add(Program::new("chrome.exe", ""));
        assert_eq!(ports_of(&items, &ticks), "443");
        ticks.clear();
        ticks.add(Program::new("server.exe", ""));
        assert_eq!(ports_of(&items, &ticks), "9000");
    }

    #[::core::prelude::v1::test]
    fn folders_compare_across_separators_and_case() {
        assert_eq!(folder_of(r"C:\Apps\A.exe"), folder_of("c:/apps/b.exe"));
        assert_ne!(folder_of("/usr/bin/a"), folder_of("/usr/lib/a"));
        assert_eq!(folder_of("bare"), None);
    }
}
