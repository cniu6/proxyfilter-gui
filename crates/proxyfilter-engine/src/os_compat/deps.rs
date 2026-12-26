//! Linux tools the takeover engines need, and the one command that installs the
//! missing ones. The command is built only from fixed package names; nothing
//! typed or read from a file ever reaches the root shell.

use super::{find_in_path, HostEnvironment};

/// Something an engine needs that this system does not have yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(serde::Deserialize))]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(serde::Deserialize))]
pub enum PackageManager {
    Apt,
    Dnf,
    Yum,
    Pacman,
    Zypper,
    Apk,
}

impl PackageManager {
    const ALL: [(Self, &'static str); 6] = [
        (Self::Apt, "apt-get"),
        (Self::Dnf, "dnf"),
        (Self::Yum, "yum"),
        (Self::Pacman, "pacman"),
        (Self::Zypper, "zypper"),
        (Self::Apk, "apk"),
    ];

    pub fn detect() -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|(_, bin)| find_in_path(bin).is_some())
            .map(|(manager, _)| manager)
    }

    fn package(self, dependency: Dependency) -> Option<&'static str> {
        match dependency {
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
            Self::Apk => format!("apk add {packages}"),
        }
    }
}

/// What is missing for the engines on this machine. Empty off Linux.
pub fn missing_dependencies(env: &HostEnvironment) -> Vec<Dependency> {
    if env.os_family != "linux" {
        return Vec::new();
    }
    let mut missing = Vec::new();
    if find_in_path("ip").is_none() {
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

/// The same work as one line to paste into a terminal.
pub fn terminal_command(script: &str, elevated: bool) -> String {
    if elevated {
        script.to_owned()
    } else {
        // `install_script` never produces a single quote.
        format!("sudo sh -c '{script}'")
    }
}

/// Whether this process can run a root command: it is root already, or the
/// desktop can ask for authorization through Polkit.
pub fn can_run_as_root(elevated: bool) -> bool {
    elevated || find_in_path("pkexec").is_some()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(serde::Deserialize))]
pub enum InstallError {
    /// The authorization prompt was closed or refused; nothing ran.
    Denied,
    /// The command ran and failed, with its exit code when it has one.
    Failed(Option<i32>),
}

/// Run `script` as root, asking through `pkexec` when this process is not.
/// Blocks for as long as the prompt and the package manager take.
#[cfg(target_os = "linux")]
pub fn run_install(script: &str, elevated: bool) -> Result<(), InstallError> {
    use std::process::Command;
    use std::time::{Duration, Instant};

    let mut command = if elevated {
        Command::new("/bin/sh")
    } else {
        let pkexec = find_in_path("pkexec").ok_or(InstallError::Failed(None))?;
        let mut command = Command::new(pkexec);
        command.arg("/bin/sh");
        command
    };
    command.args(["-c", script]);
    let deadline = Instant::now() + Duration::from_secs(600);
    let output = crate::unix_command::output(&mut command, &[], deadline, 4 * 1024 * 1024)
        .map_err(|_| InstallError::Failed(None))?;
    match output.status.code() {
        Some(0) => Ok(()),
        // pkexec: 126 is a dismissed prompt, 127 a refused authorization.
        Some(126 | 127) if !elevated => Err(InstallError::Denied),
        code => Err(InstallError::Failed(code)),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn run_install(_script: &str, _elevated: bool) -> Result<(), InstallError> {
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
                Some(PackageManager::Apk)
            )
            .unwrap(),
            "apk add iproute2 && modprobe tun"
        );
        assert_eq!(install_script(&[Dependency::Iproute2], None), None);
        assert_eq!(install_script(&[], Some(PackageManager::Apt)), None);
    }
}
