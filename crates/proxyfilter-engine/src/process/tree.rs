//! Parent/child view of the running processes, used to show which programs
//! belong to one window. Read-only: it never decides how traffic is routed.
use super::RunningProcessInfo;
use std::collections::{HashMap, HashSet};

/// One process with its parent. `path` is empty when the owner may not be
/// inspected; `parent` is 0 when unknown.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(serde::Deserialize))]
pub struct ProcessNode {
    pub pid: u32,
    pub parent: u32,
    pub name: String,
    pub path: String,
}

/// How a process relates to the one it was found from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(serde::Deserialize))]
pub enum FamilyRole {
    /// The process the search started from.
    Origin,
    /// Installed together with it: helpers, renderers, updaters, launchers.
    SameApp,
    /// Started by it but installed elsewhere, so other software may share it.
    Launched,
}

/// One process of a family, in parent-before-child order.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(serde::Deserialize))]
pub struct FamilyMember {
    pub node: ProcessNode,
    pub role: FamilyRole,
}

fn clean(path: &str) -> String {
    path.replace('\\', "/").to_lowercase()
}

/// Folders many unrelated programs share; living in one says nothing about
/// belonging to the same application.
fn is_shared_folder(folder: &str) -> bool {
    const SHARED: &[&str] = &[
        "",
        "/bin",
        "/sbin",
        "/usr/bin",
        "/usr/sbin",
        "/usr/local/bin",
        "/usr/local/sbin",
        "/usr/lib",
        "/usr/lib64",
        "/usr/libexec",
        "/usr/games",
        "/opt",
        "/app/bin",
        "/opt/homebrew/bin",
        "/applications",
    ];
    if SHARED.contains(&folder) || folder.starts_with("/system/") {
        return true;
    }
    // Drive roots, `C:/Program Files` themselves and everything Windows ships.
    match folder.split_once(":/") {
        Some((_, rest)) => {
            matches!(rest, "" | "program files" | "program files (x86)")
                || rest == "windows"
                || rest.starts_with("windows/")
        }
        None => folder.ends_with(':'),
    }
}

/// The folder an application is installed in: the outermost macOS bundle, or
/// the executable's own folder unless unrelated programs share it.
fn install_folder(path: &str) -> Option<String> {
    let path = clean(path);
    if let Some(end) = path.find(".app/") {
        return Some(path[..end + 4].to_owned());
    }
    let (folder, _) = path.rsplit_once('/')?;
    (!is_shared_folder(folder)).then(|| folder.to_owned())
}

fn is_inside(path: &str, folder: &str) -> bool {
    clean(path)
        .strip_prefix(folder)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// Whether two executables were installed together. An unknown path never is.
fn same_app(a: &str, b: &str) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    clean(a) == clean(b)
        || install_folder(a).is_some_and(|folder| is_inside(b, &folder))
        || install_folder(b).is_some_and(|folder| is_inside(a, &folder))
}

/// Every process that belongs with `pid`: launchers above it from the same
/// installation, then all descendants. A window is often owned by a helper
/// (Steam) or leaves the network to one (browsers, Electron), so a rule that
/// names only the window's own executable can miss the traffic.
pub fn family_of(nodes: &[ProcessNode], pid: u32) -> Vec<FamilyMember> {
    let by_pid: HashMap<u32, &ProcessNode> = nodes.iter().map(|n| (n.pid, n)).collect();
    let Some(origin) = by_pid.get(&pid).copied() else {
        return Vec::new();
    };
    let mut top = origin;
    let mut climbed = HashSet::from([origin.pid]);
    while let Some(parent) = by_pid.get(&top.parent).copied() {
        // A reused PID can make a loop; `climbed` ends it.
        if !same_app(&parent.path, &top.path) || !climbed.insert(parent.pid) {
            break;
        }
        top = parent;
    }
    let mut children: HashMap<u32, Vec<&ProcessNode>> = HashMap::new();
    for node in nodes {
        if node.pid != node.parent {
            children.entry(node.parent).or_default().push(node);
        }
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut stack = vec![top];
    while let Some(node) = stack.pop() {
        if !seen.insert(node.pid) {
            continue;
        }
        let role = if node.pid == pid {
            FamilyRole::Origin
        } else if same_app(&node.path, &origin.path) || same_app(&node.path, &top.path) {
            FamilyRole::SameApp
        } else {
            FamilyRole::Launched
        };
        out.push(FamilyMember {
            node: node.clone(),
            role,
        });
        if let Some(list) = children.get(&node.pid) {
            stack.extend(list.iter().rev().copied());
        }
    }
    out
}

/// Executable metadata of one process, for a window that names its owner.
pub fn lookup_process(pid: u32) -> Option<RunningProcessInfo> {
    super::process_by_pid(pid, "")
}

/// Every process the system lets us see, with parents. Call it from a
/// blocking worker, never from the UI thread.
pub fn list_process_nodes() -> Vec<ProcessNode> {
    #[cfg(windows)]
    {
        super::windows_tree::nodes()
    }
    #[cfg(target_os = "linux")]
    {
        super::linux_procfs::nodes(std::path::Path::new("/proc"))
    }
    #[cfg(target_os = "macos")]
    {
        super::macos_libproc::nodes()
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(pid: u32, parent: u32, path: &str) -> ProcessNode {
        ProcessNode {
            pid,
            parent,
            name: path.rsplit(['/', '\\']).next().unwrap().to_owned(),
            path: path.to_owned(),
        }
    }

    fn roles(nodes: &[ProcessNode], pid: u32) -> Vec<(u32, FamilyRole)> {
        family_of(nodes, pid)
            .into_iter()
            .map(|m| (m.node.pid, m.role))
            .collect()
    }

    #[test]
    fn a_browser_window_brings_its_helpers_and_marks_foreign_children() {
        let nodes = [
            node(1, 0, r"C:\Windows\explorer.exe"),
            node(
                10,
                1,
                r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            ),
            node(
                11,
                10,
                r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            ),
            node(12, 10, r"C:\Program Files\Zoom\zoom.exe"),
            node(20, 1, r"C:\Program Files\Other\other.exe"),
        ];
        assert_eq!(
            roles(&nodes, 10),
            [
                (10, FamilyRole::Origin),
                (11, FamilyRole::SameApp),
                (12, FamilyRole::Launched),
            ]
        );
    }

    #[test]
    fn a_window_owned_by_a_helper_climbs_to_its_launcher() {
        let nodes = [
            node(1, 0, r"C:\Windows\explorer.exe"),
            node(5, 1, r"C:\Program Files (x86)\Steam\steam.exe"),
            node(
                6,
                5,
                r"C:\Program Files (x86)\Steam\bin\cef\cef.win7x64\steamwebhelper.exe",
            ),
            node(7, 5, r"D:\Games\Portal\portal.exe"),
        ];
        assert_eq!(
            roles(&nodes, 6),
            [
                (5, FamilyRole::SameApp),
                (6, FamilyRole::Origin),
                (7, FamilyRole::Launched),
            ]
        );
    }

    #[test]
    fn programs_in_a_shared_folder_are_not_one_application() {
        let nodes = [
            node(1, 0, "/usr/lib/systemd/systemd"),
            node(2, 1, "/usr/bin/bash"),
            node(3, 2, "/usr/bin/xterm"),
            node(4, 3, "/usr/bin/curl"),
        ];
        // The shell that started the terminal is not part of it.
        assert_eq!(
            roles(&nodes, 3),
            [(3, FamilyRole::Origin), (4, FamilyRole::Launched)]
        );
        assert!(same_app("/usr/bin/xterm", "/usr/bin/xterm"));
        assert!(!same_app("", ""));
    }

    #[test]
    fn a_mac_bundle_owns_every_helper_inside_it() {
        let app = "/Applications/Google Chrome.app/Contents";
        let nodes = [
            node(1, 0, "/sbin/launchd"),
            node(2, 1, &format!("{app}/MacOS/Google Chrome")),
            node(
                3,
                2,
                &format!("{app}/Frameworks/X.framework/Helpers/Google Chrome Helper.app/Contents/MacOS/Google Chrome Helper"),
            ),
            node(4, 1, "/Applications/Other.app/Contents/MacOS/Other"),
        ];
        assert_eq!(
            roles(&nodes, 2),
            [(2, FamilyRole::Origin), (3, FamilyRole::SameApp)]
        );
    }

    #[test]
    fn a_parent_loop_from_a_reused_pid_ends() {
        let nodes = [
            node(8, 9, "/opt/app/a"),
            node(9, 8, "/opt/app/b"),
            node(3, 3, "/opt/app/self"),
        ];
        assert_eq!(roles(&nodes, 8).len(), 2);
        assert_eq!(roles(&nodes, 3), [(3, FamilyRole::Origin)]);
        assert!(family_of(&nodes, 77).is_empty());
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    #[test]
    fn the_live_tree_links_a_child_to_this_process() {
        #[cfg(windows)]
        let mut child = std::process::Command::new("ping")
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        #[cfg(not(windows))]
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        // The fork shows our own image until exec has finished.
        let mut found = None;
        for _ in 0..50 {
            found = family_of(&list_process_nodes(), std::process::id())
                .into_iter()
                .find(|m| m.node.pid == child.id() && m.role == FamilyRole::Launched);
            if found.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let info = lookup_process(child.id());
        let _ = child.kill();
        let _ = child.wait();
        let found = found.expect("the child is listed under its parent");
        assert_eq!(found.node.parent, std::process::id());
        assert_eq!(info.unwrap().name, found.node.name);
    }
}
