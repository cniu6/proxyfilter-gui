//! Which processes on this machine serve a configured local node.
//!
//! Decided from the listening sockets and the process tree alone, so it holds
//! for any proxy core, whatever it is called:
//!
//! 1. the owner of the node's listening port (UDP when nothing listens on TCP);
//! 2. helpers it started from its own folder (plugins, worker processes);
//! 3. the other listening programs of the same application, which the core can
//!    hand connections to (a front end forwarding to a second core).
//!
//! None of these may be sent back to that node, or their traffic circles.
//! Open connections are deliberately not consulted: they come and go, and a
//! core must not drop out of the list between two requests.

use crate::connections::{listener_matches_endpoint, OwnedSocket};
use proxyfilter_core::TransportProtocol;
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;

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
/// The same for folders people drop unrelated downloads into, by name.
const LOOSE_FOLDERS: &[&str] = &["desktop", "downloads"];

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

/// The folder of `path`, unless unrelated programs share it.
fn own_folder(path: &str) -> Option<String> {
    let path = normalized(path);
    let dir = folder(&path);
    let lower = dir.to_lowercase();
    let loose = lower.rsplit('/').next().unwrap_or_default();
    // A bare drive or root holds anything.
    let shallow = dir.matches('/').count() == 0;
    (!shallow && !SHARED_FOLDERS.contains(&lower.as_str()) && !LOOSE_FOLDERS.contains(&loose))
        .then(|| dir.to_owned())
}

fn within(path: &str, dir: &str) -> bool {
    folder(&normalized(path))
        .strip_prefix(dir)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Whether `child` lives in `parent`'s folder or below it.
fn inside(child: &str, parent: &str) -> bool {
    let parent = normalized(parent);
    let dir = folder(&parent);
    !dir.is_empty() && within(child, dir)
}

fn is_launcher(process: &Process) -> bool {
    let path = normalized(&process.path).to_lowercase();
    let name = path.rsplit('/').next().unwrap_or_default();
    LAUNCHERS.contains(&name.strip_suffix(".exe").unwrap_or(name))
}

/// Whether two programs are parts of one application: they sit in one folder
/// of their own, or one program started both from inside its folder.
fn same_application(procs: &HashMap<u32, Process>, a: &Process, b: &Process) -> bool {
    if own_folder(&a.path).is_some_and(|dir| folder(&normalized(&b.path)) == dir) {
        return true;
    }
    a.parent == b.parent
        && a.parent > 4
        && procs.get(&a.parent).is_some_and(|parent| {
            !is_launcher(parent)
                && own_folder(&parent.path)
                    .is_some_and(|dir| within(&a.path, &dir) && within(&b.path, &dir))
        })
}

/// The processes serving `endpoints`, each with its executable path (empty
/// when it cannot be read). `own_pid` and system processes never count.
pub(super) fn serving(
    sockets: &[OwnedSocket],
    procs: &HashMap<u32, Process>,
    endpoints: &[(Option<IpAddr>, u16)],
    own_pid: u32,
) -> HashMap<u32, String> {
    let counts = |pid: u32| pid > 4 && pid != own_pid;
    let mut found = HashSet::new();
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
        found.extend(matching(protocol).map(|s| s.pid).filter(|&pid| counts(pid)));
    }
    // Programs of the same application that accept connections.
    let listeners: HashSet<u32> = sockets
        .iter()
        .filter(|s| s.listening && counts(s.pid))
        .map(|s| s.pid)
        .collect();
    let seeds: Vec<u32> = found.iter().copied().collect();
    for seed in seeds {
        let Some(me) = procs.get(&seed) else { continue };
        found.extend(listeners.iter().copied().filter(|pid| {
            procs
                .get(pid)
                .is_some_and(|other| same_application(procs, me, other))
        }));
    }
    // Their helpers and workers, and the master of a worker.
    let mut frontier: Vec<u32> = found.iter().copied().collect();
    while let Some(pid) = frontier.pop() {
        let Some(me) = procs.get(&pid) else { continue };
        for (&other, process) in procs {
            let helper = process.parent == pid && inside(&process.path, &me.path);
            let master = other == me.parent && same_path(&process.path, &me.path);
            if (helper || master) && counts(other) && found.insert(other) {
                frontier.push(other);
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

    fn socket(pid: u32, local: &str, protocol: TransportProtocol) -> OwnedSocket {
        OwnedSocket {
            protocol,
            local: local.parse::<SocketAddr>().unwrap(),
            listening: protocol == TransportProtocol::Tcp,
            pid,
        }
    }

    fn listen(pid: u32, local: &str) -> OwnedSocket {
        socket(pid, local, TransportProtocol::Tcp)
    }

    fn udp(pid: u32, local: &str) -> OwnedSocket {
        socket(pid, local, TransportProtocol::Udp)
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
        let mut pids: Vec<u32> = serving(sockets, procs, &[(None, port)], 999)
            .into_keys()
            .collect();
        pids.sort_unstable();
        pids
    }

    #[test]
    fn a_front_end_and_a_second_core_of_one_application_both_count() {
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
            // An unrelated local service stays a normal program.
            listen(50, "127.0.0.1:3000"),
        ];
        assert_eq!(run(&sockets, &procs, 2080), [30, 40]);
    }

    #[test]
    fn two_cores_in_one_folder_count_however_they_were_started() {
        let procs = procs(&[
            (10, 1, "/usr/bin/bash"),
            (20, 10, "/opt/pair/front"),
            (30, 10, "/opt/pair/back"),
        ]);
        let sockets = [listen(20, "127.0.0.1:7890"), listen(30, "127.0.0.1:7891")];
        assert_eq!(run(&sockets, &procs, 7890), [20, 30]);
    }

    #[test]
    fn sharing_a_folder_or_a_parent_of_many_programs_is_not_enough() {
        let procs = procs(&[
            (10, 1, "/usr/bin/supervisord"),
            (20, 10, "/usr/bin/ssh"),
            (30, 10, "/usr/bin/redis-server"),
            (40, 1, r"C:\Users\a\Downloads\core.exe"),
            (50, 1, r"C:\Users\a\Downloads\server.exe"),
        ]);
        let sockets = [
            listen(20, "127.0.0.1:1080"),
            listen(30, "127.0.0.1:6379"),
            listen(40, "127.0.0.1:1081"),
            listen(50, "127.0.0.1:8000"),
        ];
        assert_eq!(run(&sockets, &procs, 1080), [20]);
        assert_eq!(run(&sockets, &procs, 1081), [40]);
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
