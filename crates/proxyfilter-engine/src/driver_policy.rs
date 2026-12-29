//! Windows settings that keep a kernel driver from loading, and the one of them
//! this program can change when the person asks: memory integrity (HVCI).
//!
//! Nothing here runs on its own. A policy set by an organization or locked in
//! firmware is reported and left alone, and the Windows Driver Policy is only
//! detected: removing it means editing the boot partition, which cannot be
//! undone from a running system.

/// Windows refused to load the driver: `ERROR_INVALID_IMAGE_HASH` (577) or
/// `ERROR_DRIVER_BLOCKED` (1275).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DriverRefused {
    pub code: u32,
    message: &'static str,
}

impl DriverRefused {
    pub fn from_code(code: u32) -> Option<Self> {
        let message = match code {
            577 => "Windows 拒绝了驱动的签名 (ERROR_INVALID_IMAGE_HASH, 577)",
            1275 => "Windows 拦下了驱动 (ERROR_DRIVER_BLOCKED, 1275)",
            _ => return None,
        };
        Some(Self { code, message })
    }
}

impl std::fmt::Display for DriverRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message)
    }
}

impl std::error::Error for DriverRefused {}

/// Typed Win32 error returned when opening a kernel driver fails for a reason
/// other than explicit signature/policy refusal (`577` / `1275`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DriverOpenError {
    pub code: u32,
}

impl DriverOpenError {
    pub fn new(code: u32) -> Self {
        Self { code }
    }
}

impl std::fmt::Display for DriverOpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Win32 error {}", self.code)
    }
}

impl std::error::Error for DriverOpenError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MemoryIntegrity {
    #[default]
    Off,
    /// On, and the person at this computer may turn it off.
    On,
    /// On and locked in firmware (UEFI lock).
    Locked,
    /// On by an organization's group or device-management policy.
    Managed,
}

/// What on this computer can keep a driver out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DriverBlocks {
    pub memory_integrity: MemoryIntegrity,
    /// The Windows Driver Policy is enforcing: drivers without a trusted
    /// Microsoft signature are refused.
    pub driver_policy: bool,
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn classify(enabled: bool, locked: bool, managed: bool) -> MemoryIntegrity {
    match (enabled, managed, locked) {
        (false, ..) => MemoryIntegrity::Off,
        (true, true, _) => MemoryIntegrity::Managed,
        (true, false, true) => MemoryIntegrity::Locked,
        (true, false, false) => MemoryIntegrity::On,
    }
}

/// Whether `CiTool -lp -json` lists the Windows Driver Policy as enforced. Its
/// audit twin only logs, and has another identifier.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn enforced(listing: &str) -> bool {
    const ENFORCE: &str = "8f9cb695-5d48-48d6-a329-7202b44607e3";
    let Ok(value) = serde_json::from_str::<serde_json::Value>(listing) else {
        return false;
    };
    value["Policies"].as_array().is_some_and(|policies| {
        policies.iter().any(|policy| {
            policy["PolicyID"]
                .as_str()
                .is_some_and(|id| id.trim_matches(['{', '}']).eq_ignore_ascii_case(ENFORCE))
                && policy["IsEnforced"].as_bool() == Some(true)
        })
    })
}

#[cfg(windows)]
mod windows_impl;
#[cfg(windows)]
pub use windows_impl::{
    driver_blocks, memory_integrity_turned_off_here, restart_windows, set_memory_integrity,
};

#[cfg(not(windows))]
pub fn driver_blocks() -> DriverBlocks {
    DriverBlocks::default()
}

#[cfg(not(windows))]
pub fn set_memory_integrity(_enabled: bool) -> anyhow::Result<()> {
    anyhow::bail!("内存完整性只在 Windows 上存在")
}

#[cfg(not(windows))]
pub fn memory_integrity_turned_off_here() -> bool {
    false
}

#[cfg(not(windows))]
pub fn restart_windows() -> anyhow::Result<()> {
    anyhow::bail!("只支持重启 Windows")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_organization_or_a_firmware_lock_is_left_alone() {
        assert_eq!(classify(false, true, true), MemoryIntegrity::Off);
        assert_eq!(classify(true, false, false), MemoryIntegrity::On);
        assert_eq!(classify(true, true, false), MemoryIntegrity::Locked);
        assert_eq!(classify(true, true, true), MemoryIntegrity::Managed);
    }

    #[test]
    fn only_the_enforcing_driver_policy_counts() {
        let listing = |id: &str, on: bool| {
            format!(r#"{{"Policies":[{{"PolicyID":"{id}","IsEnforced":{on}}}]}}"#)
        };
        assert!(enforced(&listing(
            "8F9CB695-5D48-48D6-A329-7202B44607E3",
            true
        )));
        assert!(enforced(&listing(
            "{8f9cb695-5d48-48d6-a329-7202b44607e3}",
            true
        )));
        assert!(!enforced(&listing(
            "8f9cb695-5d48-48d6-a329-7202b44607e3",
            false
        )));
        assert!(!enforced(&listing(
            "784c4414-79f4-4c32-a6a5-f0fb42a51d0d",
            true
        )));
        assert!(!enforced("not json"));
    }

    #[test]
    fn only_load_refusals_are_typed() {
        assert_eq!(DriverRefused::from_code(1275).map(|e| e.code), Some(1275));
        assert_eq!(DriverRefused::from_code(577).map(|e| e.code), Some(577));
        assert_eq!(DriverRefused::from_code(5), None);
    }

    /// Changes this computer's registry, so only a throwaway CI machine runs it.
    #[cfg(windows)]
    #[test]
    #[ignore = "writes the memory integrity setting; run on a disposable machine as administrator"]
    fn memory_integrity_turns_off_and_back_on() {
        assert_eq!(std::env::var("PF_DISPOSABLE_MACHINE").as_deref(), Ok("1"));
        println!("before: {:?}", driver_blocks());
        set_memory_integrity(true).unwrap();
        assert_eq!(driver_blocks().memory_integrity, MemoryIntegrity::On);
        set_memory_integrity(false).unwrap();
        assert_eq!(driver_blocks().memory_integrity, MemoryIntegrity::Off);
        assert!(memory_integrity_turned_off_here());
        set_memory_integrity(true).unwrap();
        assert!(!memory_integrity_turned_off_here());
        set_memory_integrity(false).unwrap();
    }
}
