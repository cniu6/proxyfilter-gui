//! Linux tools the takeover engines need, and the one command that installs the
//! missing ones. The command is built only from fixed package names; nothing
//! typed or read from a file ever reaches the root shell.

use super::{find_in_path, find_iproute2, find_system_tool, HostEnvironment};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Something an engine needs that this system does not have yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Dependency {
    Iproute2,
    Nftables,
    /// `/dev/net/tun` is absent; the kernel module has to be loaded.
    TunModule,
}

impl Dependency {
    pub fn name(self) -> &'static str {
        match self {
            Self::Iproute2 => "iproute2",
            Self::Nftables => "nftables",
            Self::TunModule => "tun",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PackageManager {
    Apt,
    Dnf,
    Yum,
    Pacman,
    Zypper,
    Apk,
    Xbps,
    Emerge,
    Eopkg,
}

impl PackageManager {
    const ALL: [(Self, &'static str); 9] = [
        (Self::Apt, "apt-get"),
        (Self::Dnf, "dnf"),
        (Self::Yum, "yum"),
        (Self::Pacman, "pacman"),
        (Self::Zypper, "zypper"),
        (Self::Apk, "apk"),
        (Self::Xbps, "xbps-install"),
        (Self::Emerge, "emerge"),
        (Self::Eopkg, "eopkg"),
    ];

    pub fn detect() -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|(_, bin)| find_in_path(bin).is_some())
            .map(|(manager, _)| manager)
    }

    fn package(self, dependency: Dependency) -> Option<&'static str> {
        match dependency {
            Dependency::Iproute2 if self == Self::Emerge => Some("sys-apps/iproute2"),
            Dependency::Nftables if self == Self::Emerge => Some("net-firewall/nftables"),
            Dependency::Iproute2 if matches!(self, Self::Dnf | Self::Yum) => Some("iproute"),
            Dependency::Iproute2 => Some("iproute2"),
            Dependency::Nftables => Some("nftables"),
            Dependency::TunModule => None,
        }
    }

    fn install(self, packages: &str) -> String {
        match self {
            // A fresh system may have no package lists yet: refresh once and retry.
            Self::Apt => {
                let get = format!("DEBIAN_FRONTEND=noninteractive apt-get install -y {packages}");
                format!("{{ {get} || {{ apt-get update && {get}; }}; }}")
            }
            Self::Dnf => format!("dnf install -y {packages}"),
            Self::Yum => format!("yum install -y {packages}"),
            Self::Pacman => format!("pacman -S --needed --noconfirm {packages}"),
            Self::Zypper => format!("zypper --non-interactive install {packages}"),
            // Alpine images and live systems often start without an index.
            Self::Apk => {
                let get = format!("apk add {packages}");
                format!("{{ {get} || {{ apk update && {get}; }}; }}")
            }
            // `-S` refreshes the repository index first.
            Self::Xbps => format!("xbps-install -Sy {packages}"),
            Self::Emerge => format!("emerge --noreplace {packages}"),
            Self::Eopkg => format!("eopkg install -y {packages}"),
        }
    }
}

/// What is missing for the engines on this machine. Empty off Linux.
pub fn missing_dependencies(env: &HostEnvironment) -> Vec<Dependency> {
    if env.os_family != "linux" {
        return Vec::new();
    }
    let mut missing = Vec::new();
    if find_iproute2().is_none() {
        missing.push(Dependency::Iproute2);
    }
    if find_in_path("nft").is_none() {
        missing.push(Dependency::Nftables);
    }
    if !env.linux_tun_device {
        missing.push(Dependency::TunModule);
    }
    missing
}

/// The root shell script that installs `missing`. `None` when a package is
/// needed and the system's package manager is not one we know.
pub fn install_script(missing: &[Dependency], manager: Option<PackageManager>) -> Option<String> {
    let mut packages = Vec::new();
    for &dependency in missing {
        if dependency != Dependency::TunModule {
            packages.push(manager?.package(dependency)?);
        }
    }
    let mut steps = Vec::new();
    if !packages.is_empty() {
        steps.push(manager?.install(&packages.join(" ")));
    }
    if missing.contains(&Dependency::TunModule) {
        steps.push("modprobe tun".to_owned());
    }
    (!steps.is_empty()).then(|| steps.join(" && "))
}

/// Verify `script` matches one of the fixed install templates produced by
/// [`install_script`]. Prevents any caller mistake from running arbitrary
/// commands or injected shell metacharacters in a privileged shell.
pub(crate) fn is_allowed_install_script(script: &str) -> bool {
    if script.is_empty() {
        return false;
    }
    if install_script(&[Dependency::TunModule], None).as_deref() == Some(script) {
        return true;
    }
    const DEP_SETS: [&[Dependency]; 8] = [
        &[Dependency::Iproute2],
        &[Dependency::Nftables],
        &[Dependency::Iproute2, Dependency::Nftables],
        &[Dependency::Nftables, Dependency::Iproute2],
        &[Dependency::Iproute2, Dependency::TunModule],
        &[Dependency::Nftables, Dependency::TunModule],
        &[
            Dependency::Iproute2,
            Dependency::Nftables,
            Dependency::TunModule,
        ],
        &[
            Dependency::Nftables,
            Dependency::Iproute2,
            Dependency::TunModule,
        ],
    ];
    for (manager, _) in PackageManager::ALL {
        for deps in DEP_SETS {
            if install_script(deps, Some(manager)).as_deref() == Some(script) {
                return true;
            }
        }
    }
    false
}

/// On Linux, a non-root process with `CAP_NET_ADMIN` sets `is_elevated = true`
/// for network engines but still lacks real root privileges (`geteuid() == 0`)
/// needed for package managers and `modprobe`.
fn effective_root(elevated: bool) -> bool {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: `geteuid` has no preconditions and never fails.
        elevated && unsafe { libc::geteuid() == 0 }
    }
    #[cfg(not(target_os = "linux"))]
    {
        elevated
    }
}

fn terminal_command_for(script: &str, is_root: bool, has_sudo: bool, has_doas: bool) -> String {
    if is_root {
        script.to_owned()
    } else {
        // Alpine and Void installs often ship `doas` and no `sudo`.
        let root = if !has_sudo && has_doas {
            "doas"
        } else {
            "sudo"
        };
        // `install_script` never produces a single quote.
        format!("{root} sh -c '{script}'")
    }
}

/// The same work as one line to paste into a terminal.
pub fn terminal_command(script: &str, elevated: bool) -> String {
    terminal_command_for(
        script,
        effective_root(elevated),
        find_system_tool("sudo").is_some(),
        find_system_tool("doas").is_some(),
    )
}

/// Whether this process can run a root command: it is root already, or the
/// desktop can ask for authorization through Polkit.
pub fn can_run_as_root(elevated: bool) -> bool {
    effective_root(elevated) || find_system_tool("pkexec").is_some()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(serde::Deserialize))]
pub enum InstallError {
    /// The authorization prompt was closed or refused; nothing ran.
    Denied,
    /// The command ran and failed, with its exit code when it has one.
    Failed(Option<i32>),
}

/// What the current or last install has printed, and how it ended.
#[derive(Debug, Clone, Default, serde::Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(serde::Deserialize))]
pub struct InstallProgress {
    pub output: String,
    /// `None` while it is still running.
    pub result: Option<Result<(), InstallError>>,
}

/// The newest output kept; a source build can print far more than anyone reads.
const KEPT_OUTPUT: usize = 256 * 1024;

struct Job {
    output: Vec<u8>,
    running: bool,
    result: Option<Result<(), InstallError>>,
}

static JOB: Mutex<Job> = Mutex::new(Job {
    output: Vec::new(),
    running: false,
    result: None,
});

fn job() -> MutexGuard<'static, Job> {
    JOB.lock().unwrap_or_else(PoisonError::into_inner)
}

fn keep(output: &mut Vec<u8>, chunk: &[u8]) {
    output.extend_from_slice(chunk);
    let extra = output.len().saturating_sub(KEPT_OUTPUT);
    output.drain(..extra);
}

/// Run `script` as root in the background; [`install_progress`] follows it.
/// `false` when `script` is not a known install template, an install is already
/// running, or the background thread could not be started.
pub fn start_install(script: &str, elevated: bool) -> bool {
    if !is_allowed_install_script(script) {
        return false;
    }
    {
        let mut job = job();
        if job.running {
            return false;
        }
        *job = Job {
            output: Vec::new(),
            running: true,
            result: None,
        };
    }
    let script = script.to_owned();
    let started = std::thread::Builder::new()
        .name("pf-install".to_owned())
        .spawn(move || {
            let result = run_install(&script, elevated, &mut |chunk| {
                keep(&mut job().output, chunk);
            });
            let mut job = job();
            job.running = false;
            job.result = Some(result);
        });
    if started.is_err() {
        job().running = false;
    }
    started.is_ok()
}

pub fn install_progress() -> InstallProgress {
    let job = job();
    InstallProgress {
        output: String::from_utf8_lossy(&job.output).into_owned(),
        result: job.result,
    }
}

/// Run `script` as root, asking through `pkexec` when this process is not.
/// Each command and everything it prints goes to `sink` as it arrives. Blocks
/// for as long as the prompt and the package manager take.
#[cfg(target_os = "linux")]
fn run_install(
    script: &str,
    _elevated: bool,
    sink: &mut dyn FnMut(&[u8]),
) -> Result<(), InstallError> {
    use std::process::Command;
    use std::time::{Duration, Instant};

    if !is_allowed_install_script(script) {
        return Err(InstallError::Failed(None));
    }
    // Always decide elevation from live effective UID rather than caller input
    // so non-root `CAP_NET_ADMIN` processes still go through `pkexec`.
    let is_root = unsafe { libc::geteuid() == 0 };
    let mut command = if is_root {
        Command::new("/bin/sh")
    } else {
        let pkexec = find_system_tool("pkexec").ok_or(InstallError::Failed(None))?;
        let mut command = Command::new(pkexec);
        command.arg("/bin/sh");
        command
    };
    command
        .env("PATH", super::redirect::TRUSTED_SYSTEM_PATH)
        .args(["-c", &format!("exec 2>&1; set -x; {script}")]);
    let deadline = Instant::now() + Duration::from_secs(30 * 60);
    let status = crate::unix_command::stream(&mut command, deadline, sink).map_err(|err| {
        sink(format!("{err}\n").as_bytes());
        InstallError::Failed(None)
    })?;
    match status.code() {
        Some(0) => Ok(()),
        // pkexec: 126 is a dismissed prompt, 127 a refused authorization.
        Some(126 | 127) if !is_root => Err(InstallError::Denied),
        code => Err(InstallError::Failed(code)),
    }
}

#[cfg(not(target_os = "linux"))]
fn run_install(
    _script: &str,
    _elevated: bool,
    _sink: &mut dyn FnMut(&[u8]),
) -> Result<(), InstallError> {
    Err(InstallError::Failed(None))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_use_each_system_s_package_names() {
        let both = [Dependency::Iproute2, Dependency::Nftables];
        assert_eq!(
            install_script(&both, Some(PackageManager::Dnf)).unwrap(),
            "dnf install -y iproute nftables"
        );
        assert_eq!(
            install_script(&both, Some(PackageManager::Pacman)).unwrap(),
            "pacman -S --needed --noconfirm iproute2 nftables"
        );
        assert_eq!(
            install_script(&both, Some(PackageManager::Apk)).unwrap(),
            "{ apk add iproute2 nftables || { apk update && apk add iproute2 nftables; }; }"
        );
        assert_eq!(
            install_script(&both, Some(PackageManager::Emerge)).unwrap(),
            "emerge --noreplace sys-apps/iproute2 net-firewall/nftables"
        );
        let apt = install_script(&both, Some(PackageManager::Apt)).unwrap();
        assert!(apt.contains("apt-get install -y iproute2 nftables || { apt-get update"));
        // The manual instructions wrap the script in single quotes.
        for (manager, _) in PackageManager::ALL {
            assert!(!install_script(&both, Some(manager)).unwrap().contains('\''));
        }
    }

    #[test]
    fn the_tun_module_needs_no_package_manager() {
        assert_eq!(
            install_script(&[Dependency::TunModule], None).unwrap(),
            "modprobe tun"
        );
        assert_eq!(
            install_script(
                &[Dependency::Iproute2, Dependency::TunModule],
                Some(PackageManager::Xbps)
            )
            .unwrap(),
            "xbps-install -Sy iproute2 && modprobe tun"
        );
        assert_eq!(install_script(&[Dependency::Iproute2], None), None);
        assert_eq!(install_script(&[], Some(PackageManager::Apt)), None);
    }

    #[test]
    fn long_output_keeps_the_newest_part() {
        let mut output = vec![b'a'; KEPT_OUTPUT];
        keep(&mut output, b"end");
        assert_eq!(output.len(), KEPT_OUTPUT);
        assert!(output.ends_with(b"aend"));
    }

    #[test]
    fn start_install_accepts_only_fixed_templates_and_rejects_injection() {
        let both = [Dependency::Iproute2, Dependency::Nftables];
        for (manager, _) in PackageManager::ALL {
            let script = install_script(&both, Some(manager)).unwrap();
            assert!(is_allowed_install_script(&script));
        }
        assert!(is_allowed_install_script("modprobe tun"));
        for bad in [
            "",
            "id",
            "modprobe tun; id",
            "modprobe tun && whoami",
            "dnf install -y iproute nftables $(id)",
            "dnf install -y iproute `id`",
            "modprobe tun\nid",
            "apt-get install -y curl",
        ] {
            assert!(
                !is_allowed_install_script(bad),
                "unexpectedly allowed script: {bad:?}"
            );
            assert!(!start_install(bad, false));
        }
    }

    #[test]
    fn terminal_command_wraps_non_root_invocations_with_sudo_or_doas() {
        assert_eq!(
            terminal_command_for("modprobe tun", true, true, false),
            "modprobe tun"
        );
        assert_eq!(
            terminal_command_for("modprobe tun", false, true, true),
            "sudo sh -c 'modprobe tun'"
        );
        assert_eq!(
            terminal_command_for("modprobe tun", false, false, true),
            "doas sh -c 'modprobe tun'"
        );
        #[cfg(target_os = "linux")]
        if unsafe { libc::geteuid() != 0 } {
            let cmd = terminal_command("modprobe tun", true);
            assert!(
                cmd.starts_with("sudo ") || cmd.starts_with("doas "),
                "non-root Linux process must never omit sudo/doas: {cmd}"
            );
        }
    }

    /// Feeds the distro check in CI with the very script the app would run.
    #[test]
    #[ignore = "prints the install script for the package manager on this machine"]
    fn print_install_script() {
        let manager = std::env::var("PF_PACKAGE_MANAGER").expect("PF_PACKAGE_MANAGER");
        let (manager, _) = PackageManager::ALL
            .into_iter()
            .find(|(_, bin)| *bin == manager)
            .expect("a known package manager");
        let both = [Dependency::Iproute2, Dependency::Nftables];
        println!("SCRIPT {}", install_script(&both, Some(manager)).unwrap());
    }
}
