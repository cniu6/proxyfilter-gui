//! Strict mode (Windows): outbound traffic is blocked from boot until the app
//! is running and routing it, for networks where nothing may leave unrouted.
//!
//! Persistent and boot-time WFP filters do the blocking, so it holds through a
//! reboot, a crash or a killed process. While the app serves traffic it adds a
//! higher-weighted permit in a dynamic session, which Windows removes by
//! itself the moment the process ends. Only outbound connections are blocked;
//! loopback, DHCP, IPv6 neighbour discovery and this program stay allowed, so
//! the app can always open and turn the mode off again.

#[cfg(windows)]
mod windows;

use anyhow::Result;
use std::path::{Path, PathBuf};

/// Base of the fixed object keys, so the filters can be removed by key even
/// without this program (see [`recovery_script`]).
const KEY_BASE: u128 = 0x8f3d_6a10_4c2b_4e7a_9d51_b0c4_2a7e_0000;
pub(crate) const PROVIDER_KEY: u128 = KEY_BASE + 0xfff0;
pub(crate) const SUBLAYER_KEY: u128 = KEY_BASE + 0xfff1;
/// Keys `KEY_BASE + 0 .. KEY_BASE + FILTER_KEYS` belong to our filters.
const FILTER_KEYS: u128 = 64;

/// What the running app lets through on top of the block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    /// An engine that sees packets on the real adapters is routing them.
    Everything,
    /// A virtual adapter is routing: only traffic sent into it, and the local
    /// network that never goes through it.
    Adapter { name: String, ipv6: bool },
    /// Only the Mixed port serves clients; the system resolver still has to
    /// look up the names of the proxy servers.
    Resolver,
}

/// Which traffic one filter matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) enum Match {
    Any,
    Loopback,
    /// fe80::/10 and ff02::/16: neighbour discovery and DHCPv6.
    LinkLocalV6,
    Dhcp,
    /// The program whose path `enable` was given.
    Program,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) struct Rule {
    pub v6: bool,
    pub permit: bool,
    pub matches: Match,
    /// Applies from driver start until the filtering service takes over.
    pub boot_time: bool,
}

/// The filters that stay installed while strict mode is on, in key order.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) fn standing_rules() -> Vec<Rule> {
    let mut rules = Vec::new();
    for boot_time in [false, true] {
        for v6 in [false, true] {
            let mut add = |permit, matches| {
                rules.push(Rule {
                    v6,
                    permit,
                    matches,
                    boot_time,
                })
            };
            add(true, Match::Loopback);
            add(true, Match::Dhcp);
            if v6 {
                add(true, Match::LinkLocalV6);
            }
            // Programs cannot be identified before the service runs.
            if !boot_time {
                add(true, Match::Program);
            }
            add(false, Match::Any);
        }
    }
    rules
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) fn filter_key(index: usize) -> u128 {
    KEY_BASE + index as u128
}

/// Whether this system has strict mode.
pub fn supported() -> bool {
    cfg!(windows)
}

/// A file every user can read that says the filters are installed. Only an
/// elevated process can see the filters themselves.
pub fn marker_path() -> Option<PathBuf> {
    let base = std::env::var_os("ProgramData")?;
    Some(
        PathBuf::from(base)
            .join("ProxyFilterGUI")
            .join("strict-mode.on"),
    )
}

/// Whether strict mode is on. An elevated process asks Windows, and clears a
/// marker left behind after the filters were removed by other means.
pub fn is_on() -> bool {
    if !supported() {
        return false;
    }
    let marker = marker_path();
    let marked = marker.as_deref().is_some_and(Path::exists);
    #[cfg(windows)]
    if crate::is_process_elevated() {
        if let Ok(installed) = windows::installed() {
            if let (false, true, Some(path)) = (installed, marked, marker) {
                let _ = std::fs::remove_file(path);
            }
            return installed;
        }
    }
    marked
}

/// Block outbound traffic from now on and after every reboot. `program` (this
/// executable) stays allowed, as do the `also_allow` programs. Calling it
/// again replaces the filters in one transaction, without a gap.
pub fn enable(program: &Path, also_allow: &[PathBuf]) -> Result<()> {
    #[cfg(windows)]
    {
        windows::enable(program, also_allow)?;
        if let Some(path) = marker_path() {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(path, b"strict mode is on\n")?;
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (program, also_allow);
        anyhow::bail!("strict mode is only available on Windows")
    }
}

/// Remove every filter strict mode installed.
pub fn disable() -> Result<()> {
    #[cfg(windows)]
    {
        windows::disable()?;
        if let Some(path) = marker_path() {
            match std::fs::remove_file(path) {
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err.into()),
                _ => {}
            }
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        anyhow::bail!("strict mode is only available on Windows")
    }
}

/// An open permit. Dropping it, or the end of the process, blocks again.
pub struct Allowance {
    #[cfg(windows)]
    _session: windows::Session,
}

/// Let `scope` through while the returned value lives.
pub fn allow(scope: &Scope) -> Result<Allowance> {
    #[cfg(windows)]
    {
        Ok(Allowance {
            _session: windows::allow(scope)?,
        })
    }
    #[cfg(not(windows))]
    {
        let _ = scope;
        anyhow::bail!("strict mode is only available on Windows")
    }
}

/// A PowerShell script that removes strict mode without this program, for the
/// case where it was deleted or cannot start.
pub fn recovery_script() -> String {
    let key = |value: u128| {
        let hex = format!("{value:032x}");
        format!(
            "{}-{}-{}-{}-{}",
            &hex[..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..]
        )
    };
    let filters: Vec<String> = (0..FILTER_KEYS)
        .map(|i| format!("'{}'", key(KEY_BASE + i)))
        .collect();
    format!(
        r#"# Removes ProxyFilterGUI strict mode and restores the network.
$ErrorActionPreference = 'Stop'
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$admin = [Security.Principal.WindowsPrincipal]::new($identity).IsInRole('Administrators')
if (-not $admin) {{
    Start-Process powershell -Verb RunAs -ArgumentList "-NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`""
    exit
}}
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class Wfp {{
    [DllImport("fwpuclnt.dll")] public static extern uint FwpmEngineOpen0(IntPtr server, uint authn, IntPtr identity, IntPtr session, out IntPtr engine);
    [DllImport("fwpuclnt.dll")] public static extern uint FwpmEngineClose0(IntPtr engine);
    [DllImport("fwpuclnt.dll")] public static extern uint FwpmFilterDeleteByKey0(IntPtr engine, ref Guid key);
    [DllImport("fwpuclnt.dll")] public static extern uint FwpmSubLayerDeleteByKey0(IntPtr engine, ref Guid key);
    [DllImport("fwpuclnt.dll")] public static extern uint FwpmProviderDeleteByKey0(IntPtr engine, ref Guid key);
}}
'@
$engine = [IntPtr]::Zero
$code = [Wfp]::FwpmEngineOpen0([IntPtr]::Zero, [uint32]::MaxValue, [IntPtr]::Zero, [IntPtr]::Zero, [ref]$engine)
if ($code -ne 0) {{ throw ('Cannot open the Windows filtering platform: 0x{{0:X8}}' -f $code) }}
$removed = 0
foreach ($text in @({filters})) {{
    $key = [Guid]$text
    if ([Wfp]::FwpmFilterDeleteByKey0($engine, [ref]$key) -eq 0) {{ $removed++ }}
}}
$key = [Guid]'{sublayer}'
[void][Wfp]::FwpmSubLayerDeleteByKey0($engine, [ref]$key)
$key = [Guid]'{provider}'
[void][Wfp]::FwpmProviderDeleteByKey0($engine, [ref]$key)
[void][Wfp]::FwpmEngineClose0($engine)
Remove-Item (Join-Path $env:ProgramData 'ProxyFilterGUI\strict-mode.on') -ErrorAction SilentlyContinue
Write-Host "Removed $removed strict mode filters."
"#,
        filters = filters.join(", "),
        sublayer = key(SUBLAYER_KEY),
        provider = key(PROVIDER_KEY),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_is_blocked_at_boot_and_after_on_both_address_families() {
        let rules = standing_rules();
        for boot_time in [false, true] {
            for v6 in [false, true] {
                let layer: Vec<_> = rules
                    .iter()
                    .filter(|r| r.v6 == v6 && r.boot_time == boot_time)
                    .collect();
                assert!(layer.iter().any(|r| !r.permit && r.matches == Match::Any));
                assert!(layer
                    .iter()
                    .any(|r| r.permit && r.matches == Match::Loopback));
                assert!(layer.iter().any(|r| r.permit && r.matches == Match::Dhcp));
                assert_eq!(
                    layer.iter().any(|r| r.matches == Match::Program),
                    !boot_time
                );
            }
        }
        assert!((rules.len() as u128) <= FILTER_KEYS);
    }

    #[test]
    fn the_recovery_script_names_every_key() {
        let script = recovery_script();
        for index in 0..standing_rules().len() {
            let hex = format!("{:012x}", filter_key(index) & 0xffff_ffff_ffff);
            assert!(script.contains(&hex), "filter {index}");
        }
        assert!(script.contains("8f3d6a10-4c2b-4e7a-9d51-b0c42a7efff1"));
    }
}
