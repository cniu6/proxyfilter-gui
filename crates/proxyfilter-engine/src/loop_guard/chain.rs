//! Which processes on this machine serve a configured local node.
//!
//! Decided from the socket table and the process tree alone, so it holds for
//! any proxy core, whatever it is called:
//!
//! 1. the owner of the node's listening port (UDP when nothing listens on TCP);
//! 2. helpers it started from its own folder (plugins, worker processes);
//! 3. the program it hands connections to on this machine, when the two belong
//!    to each other (a front end forwarding to a second core).
//!
//! None of these may be sent back to that node, or their traffic circles.

use crate::connections::{listener_matches_endpoint, OwnedSocket};
use proxyfilter_core::TransportProtocol;
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;

/// How many local hand-offs are followed from the listener.
const MAX_DEPTH: usize = 3;

/// Programs that start unrelated programs: being their child says nothing.
const LAUNCHERS: &[&str] = &[
    "bash",
    "cmd",
    "dash",
    "explorer",
    "fish",
    "gnome-shell",
    "init",
    "launchd",
    "plasmashell",
    "powershell",
    "pwsh",
    "services",
    "sh",
    "sudo",
    "svchost",
    "systemd",
    "tmux",
    "wininit",
    "zsh",
];

/// Folders shared by unrelated programs: living there says nothing either.
const SHARED_FOLDERS: &[&str] = &[
    "/bin",
    "/sbin",
    "/usr/bin",
    "/usr/sbin",
    "/usr/local/bin",
    "/opt/homebrew/bin",
    "c:/windows/system32",
    "c:/windows/syswow64",
];

pub(super) struct Process {
    pub parent: u32,
    pub path: String,
}

/// Paths compare with one separator, and without case where the OS does.
fn normalized(path: &str) -> String {
    let path = path.replace('\\', "/");
    if cfg!(any(windows, target_os = "macos")) || path.contains(':') {
        path.to_lowercase()
    } else {
        path
    }
}

pub(super) fn same_path(left: &str, right: &str) -> bool {
    normalized(left) == normalized(right)
}

fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// Whether `child` lives in `parent`'s folder or below it.
fn inside(child: &str, parent: &str) -> bool {
    let (child, parent) = (normalized(child), normalized(parent));
    let dir = folder(&parent);
    !dir.is_empty()
        && folder(&child)
            .strip_prefix(dir)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

fn is_launcher(process: Option<&Process>) -> bool {
    process.is_none_or(|p| {
        let path = normalized(&p.path).to_lowercase();
        let name = path.rsplit('/').next().unwrap_or_default();
        LAUNCHERS.contains(&name.strip_suffix(".exe").unwrap_or(name))
    })
}

/// Whether two programs that talk over this machine belong to each other.
fn related(procs: &HashMap<u32, Process>, left: u32, right: u32) -> bool {
    let (Some(a), Some(b)) = (procs.get(&left), procs.get(&right)) else {
        return false;
    };
    let own_parent = |pid: u32| pid > 4 && !is_launcher(procs.get(&pid));
    if (a.parent == right && own_parent(right)) || (b.parent == left && own_parent(left)) {
        return true;
    }
    if a.parent == b.parent && own_parent(a.parent) {
        return true;
    }
    let (a, b) = (normalized(&a.path), normalized(&b.path));
    let dir = folder(&a);
    !dir.is_empty() && dir == folder(&b) && !SHARED_FOLDERS.contains(&dir)
}

/// The processes serving `endpoints`, each with its executable path (empty
/// when it cannot be read). `own_pid` and system processes never count.
pub(super) fn serving(
    sockets: &[OwnedSocket],
    procs: &HashMap<u32, Process>,
    endpoints: &[(Option<IpAddr>, u16)],
    is_local: impl Fn(IpAddr) -> bool,
    own_pid: u32,
) -> HashMap<u32, String> {
    let counts = |pid: u32| pid > 4 && pid != own_pid;
    let mut found = HashSet::new();
    let mut frontier = Vec::new();
    for endpoint in endpoints {
        let endpoint = std::slice::from_ref(endpoint);
        let matching = |protocol: TransportProtocol| {
            sockets.iter().filter(move |s| {
                s.protocol == protocol
                    && (protocol == TransportProtocol::Udp || s.listening)
                    && listener_matches_endpoint(s.local, endpoint)
            })
        };
        // A client's random UDP port can equal a node's port, so UDP decides
        // only for a node that nothing serves over TCP.
        let protocol = if matching(TransportProtocol::Tcp).next().is_some() {
            TransportProtocol::Tcp
        } else {
            TransportProtocol::Udp
        };
        for socket in matching(protocol) {
            if counts(socket.pid) && found.insert(socket.pid) {
                frontier.push((socket.pid, 0));
            }
        }
    }
    while let Some((pid, depth)) = frontier.pop() {
        let mut next = Vec::new();
        if let Some(me) = procs.get(&pid) {
            for (&other, process) in procs {
                let helper = process.parent == pid && inside(&process.path, &me.path);
                let master = other == me.parent && same_path(&process.path, &me.path);
                let worker = process.parent == pid && same_path(&process.path, &me.path);
                if helper || master || worker {
                    next.push((other, depth));
                }
            }
        }
        if depth < MAX_DEPTH {
            for peer in sockets
                .iter()
                .filter(|s| s.pid == pid)
                .filter_map(|s| s.peer)
                .filter(|peer| is_local(peer.ip().to_canonical()))
            {
                let endpoint = [(Some(peer.ip().to_canonical()), peer.port())];
                for target in sockets
                    .iter()
                    .filter(|s| s.listening && listener_matches_endpoint(s.local, &endpoint))
                {
                    if related(procs, pid, target.pid) {
                        next.push((target.pid, depth + 1));
                    }
                }
            }
        }
        for (other, depth) in next {
            if counts(other) && found.insert(other) {
                frontier.push((other, depth));
            }
        }
    }
    found
        .into_iter()
        .map(|pid| {
            let path = procs.get(&pid).map_or_else(String::new, |p| p.path.clone());
            (pid, path)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;

    fn addr(text: &str) -> SocketAddr {
        text.parse().unwrap()
    }

    fn listen(pid: u32, local: &str) -> OwnedSocket {
        OwnedSocket {
            protocol: TransportProtocol::Tcp,
            local: addr(local),
            peer: None,
            listening: true,
            pid,
        }
    }

    fn connected(pid: u32, local: &str, peer: &str) -> OwnedSocket {
        OwnedSocket {
            protocol: TransportProtocol::Tcp,
            local: addr(local),
            peer: Some(addr(peer)),
            listening: false,
            pid,
        }
    }

    fn udp(pid: u32, local: &str) -> OwnedSocket {
        OwnedSocket {
            protocol: TransportProtocol::Udp,
            local: addr(local),
            peer: None,
            listening: false,
            pid,
        }
    }

    fn procs(list: &[(u32, u32, &str)]) -> HashMap<u32, Process> {
        list.iter()
            .map(|&(pid, parent, path)| {
                let path = path.to_owned();
                (pid, Process { parent, path })
            })
            .collect()
    }

    fn run(sockets: &[OwnedSocket], procs: &HashMap<u32, Process>, port: u16) -> Vec<u32> {
        let mut pids: Vec<u32> =
            serving(sockets, procs, &[(None, port)], |ip| ip.is_loopback(), 999)
                .into_keys()
                .collect();
        pids.sort_unstable();
        pids
    }

    #[test]
    fn a_front_end_forwarding_to_a_second_core_covers_both() {
        let procs = procs(&[
            (10, 1, r"C:\Windows\explorer.exe"),
            (20, 10, r"D:\v2rayN\v2rayN.exe"),
            (30, 20, r"D:\v2rayN\bin\sing_box\front.exe"),
            (40, 20, r"D:\v2rayN\bin\xray\renamed.exe"),
            (50, 10, r"D:\dev\server.exe"),
        ]);
        let sockets = [
            listen(30, "127.0.0.1:2080"),
            listen(40, "127.0.0.1:10808"),
            listen(50, "127.0.0.1:3000"),
            connected(30, "127.0.0.1:51000", "127.0.0.1:10808"),
            // An unrelated local service reached through the core stays a normal program.
            connected(30, "127.0.0.1:51001", "127.0.0.1:3000"),
        ];
        assert_eq!(run(&sockets, &procs, 2080), [30, 40]);
    }

    #[test]
    fn plugins_and_workers_count_but_other_children_do_not() {
        let procs = procs(&[
            (20, 1, "/opt/ss/ss-local"),
            (21, 20, "/opt/ss/plugins/v2ray-plugin"),
            (22, 20, "/opt/ss/ss-local"),
            (23, 20, "/usr/lib/firefox/firefox"),
        ]);
        assert_eq!(
            run(&[listen(20, "127.0.0.1:1080")], &procs, 1080),
            [20, 21, 22]
        );
        // A worker that holds the listener brings its master and the plugin along.
        assert_eq!(
            run(&[listen(22, "127.0.0.1:1080")], &procs, 1080),
            [20, 21, 22]
        );
    }

    #[test]
    fn udp_decides_only_when_nothing_listens_on_tcp() {
        let procs = procs(&[(20, 1, "/opt/a/core"), (30, 1, "/opt/b/client")]);
        let both = [listen(20, "127.0.0.1:7890"), udp(30, "0.0.0.0:7890")];
        assert_eq!(run(&both, &procs, 7890), [20]);
        assert_eq!(run(&[udp(30, "127.0.0.1:7890")], &procs, 7890), [30]);
    }

    #[test]
    fn our_own_process_and_system_pids_never_count() {
        let procs = procs(&[]);
        let sockets = [listen(999, "127.0.0.1:1080"), listen(4, "0.0.0.0:1080")];
        assert!(run(&sockets, &procs, 1080).is_empty());
    }
}
