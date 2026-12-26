//! Independent (non-relay) per-application `DirectNic` path.
//!
//! The relay path binds sockets that *this* process opens. The independent
//! path instead installs OS policy so the application's own packets leave on
//! the chosen NIC without passing through a ProxyFilter socket:
//!
//! - Linux: nftables (iptables when `nft` is missing) marks the traffic of a
//!   cgroup-v2 group holding the matching processes; `ip rule fwmark` sends the
//!   mark to a per-NIC routing table.
//! - macOS: a pf anchor with `route-to`. pf cannot match a process, so
//!   per-binary rules report `Unsupported`.
//! - Windows: see [`windows`]; no sound driverless variant exists.
//!
//! Planning is pure and unit tested on every platform. Applying goes through
//! the [`HostOps`] abstraction so tests use a recording fake and never run a
//! real `ip`, `nft` or `pfctl`. Every object this module creates is journaled
//! with its exact undo step, and crash leftovers are recognised only by our own
//! tagged names and number ranges.

pub mod linux;
#[cfg(any(target_os = "macos", test))]
pub mod macos;
pub mod runtime;
pub mod windows;

#[cfg(test)]
mod fake;

use ipnet::IpNet;
use parking_lot::Mutex;
use proxyfilter_core::{
    same_program, NetworkInterfaceInfo, NicMissingPolicy, RoutingRule, RuleAction,
    TransportProtocol,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::atomic::{AtomicBool, Ordering};

/// nftables table (family `inet`) owned by this feature.
pub const NFT_TABLE: &str = "pf_direct_nic";
/// iptables chains owned by this feature (mangle/OUTPUT and nat/POSTROUTING).
pub const IPT_MANGLE_CHAIN: &str = "PF_NIC_MARK";
pub const IPT_NAT_CHAIN: &str = "PF_NIC_SNAT";
/// cgroup v2 mount and our private directory below it.
pub const CGROUP_ROOT: &str = "/sys/fs/cgroup";
pub const CGROUP_DIR: &str = "proxyfilter-nic";
/// fwmark = `MARK_BASE + n`, routing table = `TABLE_BASE + n`, rule priority
/// = `PREF_BASE + n`, for `n` in `1..=MAX_NICS`. Distinct from TUN's 0x1898.
pub const MARK_BASE: u32 = 0x2e1c_0000;
pub const TABLE_BASE: u32 = 41_000;
pub const PREF_BASE: u32 = 18_000;
pub const MAX_NICS: u32 = 200;
/// TUN/redirect bypass mark; skipped by this path and disjoint from `MARK_BASE`.
pub const TUN_BYPASS_MARK: u32 = 0x1898;
/// pf anchor on macOS, nested under the stock `com.apple/*` hook.
pub const PF_ANCHOR: &str = "com.apple/proxyfilter-nic";

static ENABLED: AtomicBool = AtomicBool::new(false);
static STATUSES: Mutex<Vec<RuleStatus>> = Mutex::new(Vec::new());

/// Mirrors `AppConfig::independent_nic_path` for engines that have no config.
pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::SeqCst);
}

pub fn is_enabled() -> bool {
    ENABLED.load(Ordering::SeqCst)
}

/// Latest per-rule state, for the rules and connection views.
pub fn published_statuses() -> Vec<RuleStatus> {
    STATUSES.lock().clone()
}

pub fn publish_statuses(statuses: Vec<RuleStatus>) {
    *STATUSES.lock() = statuses;
}

/// State shown as the status chip of a per-application `DirectNic` rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PathState {
    /// OS policy is installed and at least one matching process is attached.
    Active,
    /// Installed or planned, but not effective yet (no process, NIC missing...).
    Pending,
    /// This OS or rule shape cannot use the independent path.
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleStatus {
    pub rule_id: String,
    pub state: PathState,
    /// Short English diagnostic for logs; the UI localises by `state`.
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetOs {
    Linux,
    MacOs,
    Windows,
}

impl TargetOs {
    pub fn current() -> Option<Self> {
        if cfg!(target_os = "linux") {
            Some(Self::Linux)
        } else if cfg!(target_os = "macos") {
            Some(Self::MacOs)
        } else if cfg!(windows) {
            Some(Self::Windows)
        } else {
            None
        }
    }
}

/// One process as seen by the resolver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcLite {
    pub pid: u32,
    pub name: String,
    pub path: String,
}

/// Egress of one NIC as the host routes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NicRoute {
    pub if_name: String,
    pub index: u32,
    pub mark: u32,
    pub table: u32,
    pub pref: u32,
    pub gw4: Option<Ipv4Addr>,
    pub gw6: Option<Ipv6Addr>,
    pub has4: bool,
    pub has6: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelAction {
    /// Mark with `NicRoute` at this index of `Plan::nics`.
    Mark(usize),
    /// Fail closed: the NIC is missing and the rule says `Block`.
    Drop,
}

/// One compiled match with its verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selector {
    pub rule_id: String,
    /// cgroup directory name below [`CGROUP_DIR`]; `None` when the rule has no
    /// process condition.
    pub cgroup: Option<String>,
    /// Optional owner UID filter (`meta skuid` / `--uid-owner` / pf `user`).
    /// `RoutingRule` does not expose a UID field yet, so [`compile_plan`] sets `None`.
    pub uid: Option<u32>,
    pub protocol: TransportProtocol,
    pub ports: Vec<(u16, u16)>,
    pub v4: Vec<IpNet>,
    pub v6: Vec<IpNet>,
    pub action: SelAction,
}

/// A rule in evaluation order, used to attach processes to cgroups. Rules
/// with another action still claim their processes so a higher-priority
/// proxy or direct rule is never overridden.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owner {
    pub rule_id: String,
    pub processes: Vec<String>,
    /// `Some` only for a rule that gets an independent path.
    pub cgroup: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub os: Option<TargetOs>,
    pub nics: Vec<NicRoute>,
    pub selectors: Vec<Selector>,
    pub owners: Vec<Owner>,
    pub statuses: Vec<RuleStatus>,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.selectors.is_empty()
    }
}

/// Plan, apply, revert and report: implemented per OS.
pub trait IndependentNicPolicy {
    fn plan(&self, rules: &[RoutingRule], adapters: &[NetworkInterfaceInfo]) -> Plan;
    /// Installs the plan; on any failure everything already installed is undone.
    fn apply(&mut self, plan: &Plan, procs: &[ProcLite]) -> anyhow::Result<()>;
    /// Removes exactly what this instance (or a crashed predecessor, by tag) created.
    fn revert(&mut self) -> Vec<String>;
    fn status(&self) -> Vec<RuleStatus>;
    /// Attach newly started matching processes; returns how many joined.
    fn refresh(&mut self, _procs: &[ProcLite]) -> usize {
        0
    }
}

/// Output of one host command.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CmdOutput {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl CmdOutput {
    pub fn ok(&self) -> bool {
        self.code == 0
    }
}

/// All side effects of the independent path.
pub trait HostOps {
    fn run(&self, argv: &[String], stdin: Option<&str>) -> io::Result<CmdOutput>;
    fn write(&self, path: &str, text: &str) -> io::Result<()>;
    fn read(&self, path: &str) -> io::Result<String>;
    fn mkdir(&self, path: &str) -> io::Result<()>;
    fn rmdir(&self, path: &str) -> io::Result<()>;
    fn list_dirs(&self, path: &str) -> io::Result<Vec<String>>;
}

/// One reversible host mutation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Cmd {
        argv: Vec<String>,
        stdin: Option<String>,
    },
    Mkdir(String),
    Rmdir(String),
    Write {
        path: String,
        text: String,
    },
}

impl Step {
    pub fn cmd(args: &[&str]) -> Self {
        Self::Cmd {
            argv: args.iter().map(|s| (*s).to_owned()).collect(),
            stdin: None,
        }
    }

    pub fn cmd_stdin(args: &[&str], stdin: String) -> Self {
        Self::Cmd {
            argv: args.iter().map(|s| (*s).to_owned()).collect(),
            stdin: Some(stdin),
        }
    }

    pub fn run(&self, host: &dyn HostOps) -> anyhow::Result<()> {
        match self {
            Self::Cmd { argv, stdin } => {
                let out = host
                    .run(argv, stdin.as_deref())
                    .map_err(|e| anyhow::anyhow!("{}: {e}", argv.join(" ")))?;
                anyhow::ensure!(
                    out.ok(),
                    "{} failed ({}): {}",
                    argv.join(" "),
                    out.code,
                    out.stderr.trim()
                );
                Ok(())
            }
            Self::Mkdir(path) => Ok(host.mkdir(path)?),
            Self::Rmdir(path) => Ok(host.rmdir(path)?),
            Self::Write { path, text } => Ok(host.write(path, text)?),
        }
    }
}

/// A forward step together with the exact step that undoes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reversible {
    pub forward: Step,
    pub undo: Step,
}

/// Executes steps in order and journals undos. A failure unwinds everything
/// installed so far and returns the error.
#[derive(Debug, Default)]
pub struct Journal {
    undos: Vec<Step>,
}

impl Journal {
    pub fn len(&self) -> usize {
        self.undos.len()
    }

    pub fn is_empty(&self) -> bool {
        self.undos.is_empty()
    }

    /// Journals an undo whose exact text was only known after the forward ran.
    pub fn record(&mut self, undo: Step) {
        self.undos.push(undo);
    }

    pub fn exec(&mut self, host: &dyn HostOps, step: Reversible) -> anyhow::Result<()> {
        step.forward.run(host)?;
        self.undos.push(step.undo);
        Ok(())
    }

    /// Runs every undo, newest first. Errors are collected, never fatal, so
    /// one stuck object cannot keep the rest installed. Idempotent.
    pub fn unwind(&mut self, host: &dyn HostOps) -> Vec<String> {
        let mut problems = Vec::new();
        while let Some(undo) = self.undos.pop() {
            if let Err(err) = undo.run(host) {
                problems.push(err.to_string());
            }
        }
        problems
    }
}

/// `eth1` style names reach shell-free argv and nft quoted strings; refuse
/// anything that could break either.
pub fn safe_if_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 15
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '@'))
}

/// Case-insensitive whole-value glob (`*` spans anything, `?` one char).
fn glob(pattern: &str, value: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let v: Vec<char> = value.to_lowercase().chars().collect();
    let (mut pi, mut vi) = (0, 0);
    let mut retry: Option<(usize, usize)> = None;
    while vi < v.len() {
        if pi < p.len() && p[pi] == '*' {
            pi += 1;
            retry = Some((pi, vi));
        } else if pi < p.len() && (p[pi] == '?' || p[pi] == v[vi]) {
            pi += 1;
            vi += 1;
        } else if let Some((rp, rv)) = retry {
            pi = rp;
            vi = rv + 1;
            retry = Some((rp, rv + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// Rule `processes` entry against one process: a pattern with a path
/// separator matches the full path, otherwise the executable name.
pub fn process_matches(pattern: &str, name: &str, path: &str) -> bool {
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return false;
    }
    let norm = |s: &str| s.replace('\\', "/");
    if pattern.contains('/') || pattern.contains('\\') {
        return glob(&norm(pattern), &norm(path));
    }
    if pattern.contains(['*', '?']) {
        return glob(pattern, name);
    }
    same_program(name, pattern)
}

pub fn any_process_matches(patterns: &[String], proc: &ProcLite) -> bool {
    patterns
        .iter()
        .any(|p| process_matches(p, &proc.name, &proc.path))
}

fn parse_ports(specs: &[String]) -> Option<Vec<(u16, u16)>> {
    specs
        .iter()
        .map(|s| {
            let s = s.trim();
            match s.split_once('-') {
                Some((a, b)) => {
                    let (a, b) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
                    (a <= b).then_some((a, b))
                }
                None => s.parse().ok().map(|p| (p, p)),
            }
        })
        .collect()
}

fn usable_v6(addr: &str) -> bool {
    addr.split('%')
        .next()
        .and_then(|a| a.parse::<Ipv6Addr>().ok())
        .is_some_and(|a| (a.segments()[0] & 0xffc0) != 0xfe80 && !a.is_loopback())
}

fn sanitize(id: &str) -> String {
    let s: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(32)
        .collect();
    s
}

fn find_adapter<'a>(
    adapters: &'a [NetworkInterfaceInfo],
    wanted: &str,
) -> Option<&'a NetworkInterfaceInfo> {
    adapters.iter().find(|n| {
        n.is_up && (n.id.eq_ignore_ascii_case(wanted) || n.name.eq_ignore_ascii_case(wanted))
    })
}

/// Pure planner shared by every OS. Rules with an independent-path candidate
/// shape (`DirectNic`, no domains) become selectors; everything the OS cannot
/// do becomes an `Unsupported` status, never a silent skip.
pub fn compile_plan(
    os: TargetOs,
    rules: &[RoutingRule],
    adapters: &[NetworkInterfaceInfo],
) -> Plan {
    let mut plan = Plan {
        os: Some(os),
        ..Plan::default()
    };
    let mut nic_names: BTreeSet<String> = BTreeSet::new();
    let mut resolved: Vec<(usize, Option<String>)> = Vec::new();
    let mut owners: Vec<(usize, Owner)> = Vec::new();
    for (i, rule) in rules.iter().enumerate() {
        if !rule.enabled {
            continue;
        }
        let RuleAction::DirectNic(wanted) = &rule.action else {
            if !rule.processes.is_empty() {
                owners.push((
                    i,
                    Owner {
                        rule_id: rule.id.clone(),
                        processes: rule.processes.clone(),
                        cgroup: None,
                    },
                ));
            }
            continue;
        };
        let per_app = !rule.processes.is_empty();
        let has_l4 = !rule.ports.is_empty() || rule.protocol != TransportProtocol::Any;
        // CIDR-only rules are served by the existing temporary route path.
        if !per_app && !has_l4 {
            continue;
        }
        if !rule.domains.is_empty() {
            plan.statuses.push(status(
                rule,
                PathState::Unsupported,
                "domain conditions need name resolution; the relay path serves them",
            ));
            continue;
        }
        if !matches!(
            rule.protocol,
            TransportProtocol::Any | TransportProtocol::Tcp | TransportProtocol::Udp
        ) {
            plan.statuses.push(status(
                rule,
                PathState::Unsupported,
                "protocol conditions outside TCP/UDP require the relay path",
            ));
            continue;
        }
        if rule.udp_action.as_ref().is_some_and(|a| *a != rule.action) {
            plan.statuses.push(status(
                rule,
                PathState::Unsupported,
                "separate UDP actions require per-flow evaluation on the relay path",
            ));
            continue;
        }
        if per_app && os != TargetOs::Linux {
            let detail = match os {
                TargetOs::MacOs => {
                    "pf cannot match a process or binary path; per-binary rules are unsupported on macOS"
                }
                _ => windows::LIMITATION,
            };
            plan.statuses
                .push(status(rule, PathState::Unsupported, detail));
            continue;
        }
        if parse_ports(&rule.ports).is_none() {
            plan.statuses
                .push(status(rule, PathState::Unsupported, "invalid port list"));
            continue;
        }
        if rule
            .cidrs
            .iter()
            .any(|c| c.trim().parse::<IpNet>().is_err())
        {
            plan.statuses.push(status(
                rule,
                PathState::Unsupported,
                "a CIDR entry is not a plain prefix",
            ));
            continue;
        }
        // A static policy names one interface; a set is chosen per connection.
        if proxyfilter_core::nic_strategy(wanted).is_some() {
            plan.statuses.push(status(
                rule,
                PathState::Unsupported,
                "several adapters are chosen per connection; the relay path serves them",
            ));
            continue;
        }
        let adapter = find_adapter(adapters, wanted);
        let nic = adapter.map(|a| a.name.clone());
        if let Some(name) = &nic {
            if !safe_if_name(name) {
                plan.statuses.push(status(
                    rule,
                    PathState::Unsupported,
                    "interface name has characters the policy cannot quote safely",
                ));
                continue;
            }
            nic_names.insert(name.clone());
        }
        resolved.push((i, nic));
    }
    for (n, name) in nic_names.iter().enumerate() {
        let adapter = adapters
            .iter()
            .find(|a| a.name == *name)
            .expect("name came from this list");
        let index = n as u32 + 1;
        if index > MAX_NICS {
            break;
        }
        let gw = adapter.gateway.as_deref().map(str::trim);
        plan.nics.push(NicRoute {
            if_name: name.clone(),
            index,
            mark: MARK_BASE + index,
            table: TABLE_BASE + index,
            pref: PREF_BASE + index,
            gw4: gw.and_then(|g| g.parse().ok()),
            gw6: gw.and_then(|g| g.split('%').next()?.parse().ok()),
            has4: !adapter.ipv4.is_empty(),
            has6: adapter.ipv6.iter().any(|a| usable_v6(a)),
        });
    }
    for (i, nic) in resolved {
        let rule = &rules[i];
        let ports = parse_ports(&rule.ports).unwrap_or_default();
        let (mut v4, mut v6) = (Vec::new(), Vec::new());
        for raw in &rule.cidrs {
            match raw.trim().parse::<IpNet>() {
                Ok(n @ IpNet::V4(_)) => v4.push(n.trunc()),
                Ok(n @ IpNet::V6(_)) => v6.push(n.trunc()),
                Err(_) => {}
            }
        }
        let cgroup = (!rule.processes.is_empty())
            .then(|| format!("r{}-{}", plan.selectors.len() + 1, sanitize(&rule.id)));
        if let Some(cg) = &cgroup {
            owners.push((
                i,
                Owner {
                    rule_id: rule.id.clone(),
                    processes: rule.processes.clone(),
                    cgroup: Some(cg.clone()),
                },
            ));
        }
        let idx = nic
            .as_ref()
            .and_then(|n| plan.nics.iter().position(|r| r.if_name == *n));
        let (action, state, detail) = match (idx, rule.nic_missing_policy) {
            (Some(k), _) => (
                SelAction::Mark(k),
                PathState::Pending,
                "installed; waiting for a matching process".to_owned(),
            ),
            (None, NicMissingPolicy::Block) => (
                SelAction::Drop,
                PathState::Pending,
                "NIC missing or offline; traffic blocked (fail-closed)".to_owned(),
            ),
            (None, NicMissingPolicy::FallbackDirect) => {
                plan.statuses.push(status(
                    rule,
                    PathState::Pending,
                    "NIC missing or offline; falling back to the default route",
                ));
                continue;
            }
        };
        plan.statuses.push(RuleStatus {
            rule_id: rule.id.clone(),
            state,
            detail,
        });
        plan.selectors.push(Selector {
            rule_id: rule.id.clone(),
            cgroup,
            uid: None,
            protocol: rule.protocol,
            ports,
            v4,
            v6,
            action,
        });
    }
    owners.sort_by_key(|(idx, _)| *idx);
    plan.owners = owners.into_iter().map(|(_, owner)| owner).collect();
    plan
}

fn status(rule: &RoutingRule, state: PathState, detail: &str) -> RuleStatus {
    RuleStatus {
        rule_id: rule.id.clone(),
        state,
        detail: detail.to_owned(),
    }
}

/// Processes of each owner, first matching rule wins (evaluation order), so a
/// process is never attached to two NICs and a proxy/direct rule that matches
/// first keeps it. `self_pid` and pid 1 are never attached.
pub fn assign_pids(
    owners: &[Owner],
    procs: &[ProcLite],
    self_pid: u32,
) -> Vec<(String, BTreeSet<u32>)> {
    let mut claimed: BTreeSet<u32> = BTreeSet::new();
    let mut out = Vec::new();
    for owner in owners {
        let mut mine = BTreeSet::new();
        for p in procs {
            if p.pid <= 1 || p.pid == self_pid || claimed.contains(&p.pid) {
                continue;
            }
            if any_process_matches(&owner.processes, p) {
                claimed.insert(p.pid);
                if owner.cgroup.is_some() {
                    mine.insert(p.pid);
                }
            }
        }
        if let Some(cg) = &owner.cgroup {
            out.push((cg.clone(), mine));
        }
    }
    out
}

/// `net` family helper for rule text.
pub fn addr_list(nets: &[IpNet]) -> String {
    nets.iter()
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn port_list(ports: &[(u16, u16)]) -> String {
    ports
        .iter()
        .map(|(a, b)| {
            if a == b {
                a.to_string()
            } else {
                format!("{a}-{b}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Real host: `unix_command` tools and the filesystem.
#[cfg(unix)]
pub struct SystemHost;

#[cfg(unix)]
impl HostOps for SystemHost {
    fn run(&self, argv: &[String], stdin: Option<&str>) -> io::Result<CmdOutput> {
        let (prog, args) = argv.split_first().ok_or(io::ErrorKind::InvalidInput)?;
        let out = crate::unix_command::system_tool(prog, args, stdin.unwrap_or("").as_bytes())?;
        Ok(CmdOutput {
            code: out.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        })
    }

    fn write(&self, path: &str, text: &str) -> io::Result<()> {
        use std::io::Write;
        std::fs::OpenOptions::new()
            .write(true)
            .open(path)?
            .write_all(text.as_bytes())
    }

    fn read(&self, path: &str) -> io::Result<String> {
        std::fs::read_to_string(path)
    }

    fn mkdir(&self, path: &str) -> io::Result<()> {
        match std::fs::create_dir(path) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            other => other,
        }
    }

    fn rmdir(&self, path: &str) -> io::Result<()> {
        std::fs::remove_dir(path)
    }

    fn list_dirs(&self, path: &str) -> io::Result<Vec<String>> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(path)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                out.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
        out.sort();
        Ok(out)
    }
}

/// Parse a `ip rule show` line such as
/// `18001:\tfrom all fwmark 0x2e1c0001 lookup 41001` into (pref, mark, table).
pub fn parse_rule_line(line: &str) -> Option<(u32, u32, u32)> {
    let (pref, rest) = line.split_once(':')?;
    let pref = pref.trim().parse().ok()?;
    let words: Vec<&str> = rest.split_whitespace().collect();
    let after = |key: &str| {
        words
            .iter()
            .position(|w| *w == key)
            .and_then(|i| words.get(i + 1))
            .copied()
    };
    let mark = after("fwmark")?.split('/').next()?;
    let mark = u32::from_str_radix(mark.trim_start_matches("0x"), 16).ok()?;
    let table = after("lookup")?.parse().ok()?;
    Some((pref, mark, table))
}

/// Whether a parsed rule is one of ours: all three numbers sit in our ranges
/// *and* agree with each other.
pub fn is_our_rule(pref: u32, mark: u32, table: u32) -> bool {
    let n = pref.wrapping_sub(PREF_BASE);
    (1..=MAX_NICS).contains(&n) && mark == MARK_BASE + n && table == TABLE_BASE + n
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::independent_nic::fake::adapter;

    fn rule(id: &str, procs: &[&str], nic: &str) -> RoutingRule {
        RoutingRule {
            id: id.into(),
            processes: procs.iter().map(|s| (*s).into()).collect(),
            action: RuleAction::DirectNic(nic.into()),
            ..RoutingRule::default()
        }
    }

    #[test]
    fn process_patterns_match_names_globs_and_paths() {
        assert!(process_matches("Firefox", "firefox", "/usr/bin/firefox"));
        assert!(process_matches("firefox.exe", "firefox", "/x"));
        assert!(process_matches("fire*", "firefox", "/x"));
        assert!(process_matches("/usr/bin/*", "curl", "/usr/bin/curl"));
        assert!(process_matches(
            "C:\\Tools\\a.exe",
            "a.exe",
            "c:/tools/a.exe"
        ));
        assert!(!process_matches("fire", "firefox", "/x"));
        assert!(!process_matches("", "firefox", "/x"));
    }

    #[test]
    fn plan_allocates_unique_ranges_and_ignores_plain_cidr_rules() {
        let nics = [
            adapter("eth1", "10.1.0.1", false),
            adapter("wlan0", "", false),
        ];
        let mut cidr_only = rule("c", &[], "eth1");
        cidr_only.cidrs = vec!["10.0.0.0/8".into()];
        let plan = compile_plan(
            TargetOs::Linux,
            &[
                rule("a", &["curl"], "eth1"),
                cidr_only,
                rule("b", &["wget"], "wlan0"),
            ],
            &nics,
        );
        assert_eq!(plan.selectors.len(), 2);
        assert_eq!(plan.nics.len(), 2);
        let wlan = plan.nics.iter().find(|n| n.if_name == "wlan0").unwrap();
        let eth1 = plan.nics.iter().find(|n| n.if_name == "eth1").unwrap();
        assert_eq!(
            (eth1.mark, eth1.table, eth1.pref),
            (MARK_BASE + 1, TABLE_BASE + 1, PREF_BASE + 1)
        );
        assert_eq!(wlan.mark, MARK_BASE + 2);
        assert_ne!(eth1.mark, TUN_BYPASS_MARK);
        assert!(!(MARK_BASE + 1..=MARK_BASE + MAX_NICS).contains(&TUN_BYPASS_MARK));
        assert!(!(TABLE_BASE + 1..=TABLE_BASE + MAX_NICS).contains(&1897));
        assert!(!(TABLE_BASE + 1..=TABLE_BASE + MAX_NICS).contains(&1898));
        assert!(!(PREF_BASE + 1..=PREF_BASE + MAX_NICS).contains(&1899));
        assert!(eth1.has4 && !eth1.has6);
        assert!(plan.statuses.iter().all(|s| s.rule_id != "c"));
    }

    #[test]
    fn missing_nic_follows_policy() {
        let mut block = rule("a", &["curl"], "gone");
        block.nic_missing_policy = NicMissingPolicy::Block;
        let mut fb = rule("b", &["wget"], "gone");
        fb.nic_missing_policy = NicMissingPolicy::FallbackDirect;
        let plan = compile_plan(TargetOs::Linux, &[block, fb], &[]);
        assert_eq!(plan.selectors.len(), 1);
        assert_eq!(plan.selectors[0].action, SelAction::Drop);
        assert!(plan.statuses.iter().all(|s| s.state == PathState::Pending));
        assert!(plan.statuses[1].detail.contains("falling back"));
    }

    #[test]
    fn unsupported_shapes_are_reported_not_skipped() {
        let mut dom = rule("d", &["curl"], "eth1");
        dom.domains = vec!["a.com".into()];
        let bin = rule("m", &["curl"], "en1");
        let nics = [adapter("eth1", "10.1.0.1", false)];
        let l = compile_plan(TargetOs::Linux, &[dom.clone()], &nics);
        assert_eq!(l.statuses[0].state, PathState::Unsupported);
        let m = compile_plan(TargetOs::MacOs, std::slice::from_ref(&bin), &nics);
        assert_eq!(m.statuses[0].state, PathState::Unsupported);
        assert!(m.statuses[0].detail.contains("pf cannot match"));
        let w = compile_plan(TargetOs::Windows, &[bin], &nics);
        assert_eq!(w.statuses[0].state, PathState::Unsupported);
        assert!(m.selectors.is_empty() && w.selectors.is_empty());
    }

    #[test]
    fn pids_are_claimed_by_the_first_matching_rule_only() {
        let owners = vec![
            Owner {
                rule_id: "proxy".into(),
                processes: vec!["curl".into()],
                cgroup: None,
            },
            Owner {
                rule_id: "n1".into(),
                processes: vec!["curl".into(), "wget".into()],
                cgroup: Some("r1".into()),
            },
            Owner {
                rule_id: "n2".into(),
                processes: vec!["wget".into()],
                cgroup: Some("r2".into()),
            },
        ];
        let p = |pid, name: &str| ProcLite {
            pid,
            name: name.into(),
            path: format!("/usr/bin/{name}"),
        };
        let procs = [p(1, "init"), p(10, "curl"), p(11, "wget"), p(99, "wget")];
        let got = assign_pids(&owners, &procs, 99);
        assert_eq!(got[0], ("r1".to_owned(), BTreeSet::from([11])));
        assert_eq!(got[1], ("r2".to_owned(), BTreeSet::new()));
    }

    #[test]
    fn rule_line_parser_only_accepts_our_consistent_ranges() {
        let ours = parse_rule_line("18001:\tfrom all fwmark 0x2e1c0001 lookup 41001").unwrap();
        assert_eq!(ours, (18001, 0x2e1c_0001, 41001));
        assert!(is_our_rule(ours.0, ours.1, ours.2));
        let tun = parse_rule_line("1899:\tnot from all fwmark 0x1898 lookup 1898").unwrap();
        assert!(!is_our_rule(tun.0, tun.1, tun.2));
        assert!(!is_our_rule(18001, 0x2e1c_0002, 41001));
        assert!(parse_rule_line("0:\tfrom all lookup local").is_none());
    }

    #[test]
    fn journal_unwinds_newest_first_and_is_idempotent() {
        let host = fake::FakeHost::default();
        let mut j = Journal::default();
        for n in ["a", "b"] {
            j.exec(
                &host,
                Reversible {
                    forward: Step::cmd(&["x", "add", n]),
                    undo: Step::cmd(&["x", "del", n]),
                },
            )
            .unwrap();
        }
        assert!(j.unwind(&host).is_empty());
        assert!(j.unwind(&host).is_empty());
        assert_eq!(
            host.commands(),
            ["x add a", "x add b", "x del b", "x del a"]
        );
    }

    #[test]
    fn journal_failure_reports_stderr() {
        let host = fake::FakeHost::default();
        host.fail("x add b", "File exists");
        let mut j = Journal::default();
        j.exec(
            &host,
            Reversible {
                forward: Step::cmd(&["x", "add", "a"]),
                undo: Step::cmd(&["x", "del", "a"]),
            },
        )
        .unwrap();
        let err = j
            .exec(
                &host,
                Reversible {
                    forward: Step::cmd(&["x", "add", "b"]),
                    undo: Step::cmd(&["x", "del", "b"]),
                },
            )
            .unwrap_err();
        assert!(err.to_string().contains("File exists"));
        assert_eq!(j.len(), 1);
    }

    #[test]
    fn compile_plan_preserves_rule_priority_order_for_owners() {
        let nic = fake::with_gateway(fake::adapter("eth1", "10.0.0.2", false), "10.0.0.1");
        let r_nic = RoutingRule {
            id: "high-nic".into(),
            name: "high-nic".into(),
            enabled: true,
            priority: 100,
            processes: vec!["curl".into()],
            action: RuleAction::DirectNic("eth1".into()),
            ..Default::default()
        };
        let r_proxy = RoutingRule {
            id: "low-proxy".into(),
            name: "low-proxy".into(),
            enabled: true,
            priority: 50,
            processes: vec!["curl".into()],
            action: RuleAction::Proxy("p1".into()),
            ..Default::default()
        };
        let plan = compile_plan(TargetOs::Linux, &[r_nic, r_proxy], &[nic]);
        assert_eq!(plan.owners.len(), 2);
        assert_eq!(plan.owners[0].rule_id, "high-nic");
        assert!(plan.owners[0].cgroup.is_some());
        assert_eq!(plan.owners[1].rule_id, "low-proxy");
        assert!(plan.owners[1].cgroup.is_none());
    }

    #[test]
    fn safe_if_name_rejects_leading_dash_option_injection() {
        assert!(safe_if_name("eth0"));
        assert!(safe_if_name("eth0-1"));
        assert!(!safe_if_name("-eth0"));
        assert!(!safe_if_name("--delete"));
    }

    #[test]
    fn compile_plan_marks_quic_icmp_and_split_udp_action_unsupported() {
        let nics = [adapter("eth1", "10.1.0.1", false)];
        for proto in [TransportProtocol::Quic, TransportProtocol::Icmp] {
            let mut r = rule("proto", &["curl"], "eth1");
            r.protocol = proto;
            let plan = compile_plan(TargetOs::Linux, &[r], &nics);
            assert_eq!(plan.statuses.len(), 1);
            assert_eq!(
                plan.statuses[0].state,
                PathState::Unsupported,
                "protocol {proto:?} must not silently widen to all L4 traffic"
            );
            assert!(plan.selectors.is_empty());
        }
        let mut split = rule("split", &["curl"], "eth1");
        split.udp_action = Some(RuleAction::Block);
        let plan = compile_plan(TargetOs::Linux, &[split], &nics);
        assert_eq!(plan.statuses.len(), 1);
        assert_eq!(plan.statuses[0].state, PathState::Unsupported);
        assert!(plan.selectors.is_empty());
    }
}
