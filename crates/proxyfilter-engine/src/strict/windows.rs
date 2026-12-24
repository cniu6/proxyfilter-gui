//! The WFP objects of strict mode.

use super::{
    filter_key, standing_rules, Match, Rule, Scope, FILTER_KEYS, PROVIDER_KEY, SUBLAYER_KEY,
};
use crate::wfp::windows_wfp::{condition, AppIdBlob};
use anyhow::{bail, ensure, Context, Result};
use std::path::{Path, PathBuf};
use windows::core::{GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE};
use windows::Win32::NetworkManagement::IpHelper::ConvertInterfaceAliasToLuid;
use windows::Win32::NetworkManagement::Ndis::NET_LUID_LH;
use windows::Win32::NetworkManagement::WindowsFilteringPlatform::{
    FwpmEngineClose0, FwpmEngineOpen0, FwpmFilterAdd0, FwpmFilterDeleteByKey0, FwpmFilterGetByKey0,
    FwpmFreeMemory0, FwpmProviderAdd0, FwpmProviderDeleteByKey0, FwpmSubLayerAdd0,
    FwpmSubLayerDeleteByKey0, FwpmTransactionAbort0, FwpmTransactionBegin0, FwpmTransactionCommit0,
    FWPM_ACTION0, FWPM_CONDITION_ALE_APP_ID, FWPM_CONDITION_IP_LOCAL_INTERFACE,
    FWPM_CONDITION_IP_LOCAL_PORT, FWPM_CONDITION_IP_PROTOCOL, FWPM_CONDITION_IP_REMOTE_ADDRESS,
    FWPM_CONDITION_IP_REMOTE_PORT, FWPM_DISPLAY_DATA0, FWPM_FILTER0, FWPM_FILTER_CONDITION0,
    FWPM_FILTER_FLAGS, FWPM_FILTER_FLAG_BOOTTIME, FWPM_FILTER_FLAG_PERSISTENT,
    FWPM_LAYER_ALE_AUTH_CONNECT_V4, FWPM_LAYER_ALE_AUTH_CONNECT_V6, FWPM_PROVIDER0,
    FWPM_PROVIDER_FLAG_PERSISTENT, FWPM_SESSION0, FWPM_SESSION_FLAG_DYNAMIC, FWPM_SUBLAYER0,
    FWPM_SUBLAYER_FLAG_PERSISTENT, FWP_ACTION_BLOCK, FWP_ACTION_PERMIT, FWP_BYTE_BLOB_TYPE,
    FWP_UINT16, FWP_UINT64, FWP_UINT8, FWP_V4_ADDR_AND_MASK, FWP_V4_ADDR_MASK,
    FWP_V6_ADDR_AND_MASK, FWP_V6_ADDR_MASK, FWP_VALUE0,
};

const RPC_C_AUTHN_DEFAULT: u32 = 0xFFFF_FFFF;
const FILTER_NOT_FOUND: u32 = 0x8032_0003;
const IN_USE: u32 = 0x8032_000A;
const SUBLAYER_NOT_FOUND: u32 = 0x8032_0007;
const PROVIDER_NOT_FOUND: u32 = 0x8032_0005;
const WEIGHT_BLOCK: u8 = 0;
const WEIGHT_PERMIT: u8 = 8;
const WEIGHT_ALLOW: u8 = 12;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn check(code: u32, what: &str) -> Result<()> {
    ensure!(code == ERROR_SUCCESS.0, "{what} (WFP 0x{code:08X})");
    Ok(())
}

pub(super) struct Session(HANDLE);
// SAFETY: the handle is only used through `&self` calls that the filtering
// engine serialises, and closed once on drop.
unsafe impl Send for Session {}
unsafe impl Sync for Session {}

impl Session {
    fn open(dynamic: bool) -> Result<Self> {
        let mut name = wide("ProxyFilterGUI strict mode");
        let session = FWPM_SESSION0 {
            displayData: FWPM_DISPLAY_DATA0 {
                name: PWSTR(name.as_mut_ptr()),
                description: PWSTR::null(),
            },
            flags: if dynamic {
                FWPM_SESSION_FLAG_DYNAMIC
            } else {
                0
            },
            ..Default::default()
        };
        let mut handle = HANDLE::default();
        // SAFETY: `session` and its name live across the call.
        let code = unsafe {
            FwpmEngineOpen0(
                PCWSTR::null(),
                RPC_C_AUTHN_DEFAULT,
                None,
                Some(&session),
                &mut handle,
            )
        };
        check(code, "cannot open the Windows filtering platform")?;
        Ok(Self(handle))
    }

    fn transaction(&self, work: impl FnOnce() -> Result<()>) -> Result<()> {
        // SAFETY: the handle is open; a failed step aborts the transaction.
        check(unsafe { FwpmTransactionBegin0(self.0, 0) }, "begin")?;
        let result =
            work().and_then(|()| check(unsafe { FwpmTransactionCommit0(self.0) }, "commit"));
        if result.is_err() {
            unsafe {
                let _ = FwpmTransactionAbort0(self.0);
            }
        }
        result
    }

    fn delete_filters(&self) -> Result<()> {
        for index in 0..FILTER_KEYS {
            let key = GUID::from_u128(filter_key(index as usize));
            // SAFETY: the handle is open and `key` outlives the call.
            let code = unsafe { FwpmFilterDeleteByKey0(self.0, &key) };
            if code != ERROR_SUCCESS.0 && code != FILTER_NOT_FOUND {
                bail!("cannot remove a strict mode filter (WFP 0x{code:08X})");
            }
        }
        Ok(())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: the handle came from FwpmEngineOpen0 and is closed once.
        unsafe {
            let _ = FwpmEngineClose0(self.0);
        }
    }
}

/// Condition values that must stay alive until the filter is added. Boxed
/// because the conditions point at them while more are pushed.
#[derive(Default)]
#[allow(clippy::vec_box)]
struct Values {
    v4: Vec<Box<FWP_V4_ADDR_AND_MASK>>,
    v6: Vec<Box<FWP_V6_ADDR_AND_MASK>>,
    luid: Option<Box<u64>>,
    conditions: Vec<FWPM_FILTER_CONDITION0>,
}

impl Values {
    fn remote_v4(&mut self, addr: [u8; 4], prefix: u8) {
        let mask = u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0);
        let mut slot = Box::new(FWP_V4_ADDR_AND_MASK {
            addr: u32::from_be_bytes(addr),
            mask,
        });
        let mut cond = condition(FWPM_CONDITION_IP_REMOTE_ADDRESS, FWP_V4_ADDR_MASK);
        cond.conditionValue.Anonymous.v4AddrMask = &mut *slot;
        self.v4.push(slot);
        self.conditions.push(cond);
    }

    fn remote_v6(&mut self, first: u16, prefix: u8, last: u16) {
        let mut addr = [0u8; 16];
        addr[..2].copy_from_slice(&first.to_be_bytes());
        addr[14..].copy_from_slice(&last.to_be_bytes());
        let mut slot = Box::new(FWP_V6_ADDR_AND_MASK {
            addr,
            prefixLength: prefix,
        });
        let mut cond = condition(FWPM_CONDITION_IP_REMOTE_ADDRESS, FWP_V6_ADDR_MASK);
        cond.conditionValue.Anonymous.v6AddrMask = &mut *slot;
        self.v6.push(slot);
        self.conditions.push(cond);
    }

    fn port(&mut self, field: GUID, port: u16) {
        let mut cond = condition(field, FWP_UINT16);
        cond.conditionValue.Anonymous.uint16 = port;
        self.conditions.push(cond);
    }

    fn protocol(&mut self, protocol: u8) {
        let mut cond = condition(FWPM_CONDITION_IP_PROTOCOL, FWP_UINT8);
        cond.conditionValue.Anonymous.uint8 = protocol;
        self.conditions.push(cond);
    }

    fn program(&mut self, app: &AppIdBlob) {
        let mut cond = condition(FWPM_CONDITION_ALE_APP_ID, FWP_BYTE_BLOB_TYPE);
        cond.conditionValue.Anonymous.byteBlob = app.0;
        self.conditions.push(cond);
    }

    fn interface(&mut self, luid: u64) {
        let slot = self.luid.insert(Box::new(luid));
        let mut cond = condition(FWPM_CONDITION_IP_LOCAL_INTERFACE, FWP_UINT64);
        cond.conditionValue.Anonymous.uint64 = &mut **slot;
        self.conditions.push(cond);
    }
}

struct NewFilter {
    v6: bool,
    permit: bool,
    weight: u8,
    flags: FWPM_FILTER_FLAGS,
    key: Option<u128>,
}

fn add(session: &Session, filter: NewFilter, mut values: Values) -> Result<()> {
    let mut name = wide("ProxyFilterGUI strict mode");
    let mut provider = GUID::from_u128(PROVIDER_KEY);
    let mut weight = FWP_VALUE0 {
        r#type: FWP_UINT8,
        ..Default::default()
    };
    weight.Anonymous.uint8 = filter.weight;
    let mut native = FWPM_FILTER0 {
        displayData: FWPM_DISPLAY_DATA0 {
            name: PWSTR(name.as_mut_ptr()),
            description: PWSTR::null(),
        },
        flags: filter.flags,
        layerKey: if filter.v6 {
            FWPM_LAYER_ALE_AUTH_CONNECT_V6
        } else {
            FWPM_LAYER_ALE_AUTH_CONNECT_V4
        },
        subLayerKey: GUID::from_u128(SUBLAYER_KEY),
        weight,
        numFilterConditions: values.conditions.len() as u32,
        filterCondition: if values.conditions.is_empty() {
            std::ptr::null_mut()
        } else {
            values.conditions.as_mut_ptr()
        },
        action: FWPM_ACTION0 {
            r#type: if filter.permit {
                FWP_ACTION_PERMIT
            } else {
                FWP_ACTION_BLOCK
            },
            ..Default::default()
        },
        ..Default::default()
    };
    if let Some(key) = filter.key {
        native.filterKey = GUID::from_u128(key);
        native.providerKey = &mut provider;
    }
    // SAFETY: `native` points at `name`, `provider` and `values`, all alive here.
    let code = unsafe { FwpmFilterAdd0(session.0, &native, None, None) };
    check(code, "cannot add a strict mode filter")
}

fn add_standing(session: &Session, index: usize, rule: Rule, programs: &[AppIdBlob]) -> Result<()> {
    let flags = if rule.boot_time {
        FWPM_FILTER_FLAG_BOOTTIME
    } else {
        FWPM_FILTER_FLAG_PERSISTENT
    };
    let filter = |key| NewFilter {
        v6: rule.v6,
        permit: rule.permit,
        weight: if rule.permit {
            WEIGHT_PERMIT
        } else {
            WEIGHT_BLOCK
        },
        flags,
        key: Some(key),
    };
    let mut values = Values::default();
    match rule.matches {
        Match::Any => {}
        Match::Loopback if rule.v6 => values.remote_v6(0, 128, 1),
        Match::Loopback => values.remote_v4([127, 0, 0, 0], 8),
        Match::LinkLocalV6 => {
            // Two filters would need two keys; conditions on one field are OR'ed.
            values.remote_v6(0xfe80, 10, 0);
            values.remote_v6(0xff02, 16, 0);
        }
        Match::Dhcp => {
            let (local, remote) = if rule.v6 { (546, 547) } else { (68, 67) };
            values.protocol(17);
            values.port(FWPM_CONDITION_IP_LOCAL_PORT, local);
            values.port(FWPM_CONDITION_IP_REMOTE_PORT, remote);
        }
        Match::Program => {
            // Conditions on the same field are OR'ed: one filter, all programs.
            for program in programs {
                values.program(program);
            }
        }
    }
    add(session, filter(filter_key(index)), values)
}

pub(super) fn enable(program: &Path, also_allow: &[PathBuf]) -> Result<()> {
    let id = |path: &Path| {
        AppIdBlob::of(&path.to_string_lossy())
            .with_context(|| format!("no filtering id for {}", path.display()))
    };
    let mut programs = vec![id(program)?];
    for path in also_allow {
        programs.push(id(path)?);
    }
    let session = Session::open(false)?;
    session.transaction(|| {
        session.delete_filters()?;
        let provider_key = GUID::from_u128(PROVIDER_KEY);
        let sublayer_key = GUID::from_u128(SUBLAYER_KEY);
        // An open allowance keeps the sublayer in use; it can stay as it is.
        // SAFETY: keys live across the calls.
        let gone = unsafe { FwpmSubLayerDeleteByKey0(session.0, &sublayer_key) };
        if gone != IN_USE {
            ensure!(
                gone == ERROR_SUCCESS.0 || gone == SUBLAYER_NOT_FOUND,
                "cannot replace the strict mode sublayer (WFP 0x{gone:08X})"
            );
            let code = unsafe { FwpmProviderDeleteByKey0(session.0, &provider_key) };
            ensure!(
                code == ERROR_SUCCESS.0 || code == PROVIDER_NOT_FOUND || code == IN_USE,
                "cannot replace the strict mode provider (WFP 0x{code:08X})"
            );
            let mut name = wide("ProxyFilterGUI strict mode");
            let display = FWPM_DISPLAY_DATA0 {
                name: PWSTR(name.as_mut_ptr()),
                description: PWSTR::null(),
            };
            if code != IN_USE {
                let provider = FWPM_PROVIDER0 {
                    providerKey: provider_key,
                    displayData: display,
                    flags: FWPM_PROVIDER_FLAG_PERSISTENT,
                    ..Default::default()
                };
                // SAFETY: `provider` and its name live across the call.
                check(
                    unsafe { FwpmProviderAdd0(session.0, &provider, None) },
                    "cannot register the strict mode provider",
                )?;
            }
            let mut owner = provider_key;
            let sublayer = FWPM_SUBLAYER0 {
                subLayerKey: sublayer_key,
                displayData: display,
                flags: FWPM_SUBLAYER_FLAG_PERSISTENT,
                providerKey: &mut owner,
                weight: u16::MAX - 1,
                ..Default::default()
            };
            // SAFETY: `sublayer` points at `name` and `owner`, both alive.
            check(
                unsafe { FwpmSubLayerAdd0(session.0, &sublayer, None) },
                "cannot add the strict mode sublayer",
            )?;
        }
        for (index, rule) in standing_rules().into_iter().enumerate() {
            add_standing(&session, index, rule, &programs)?;
        }
        Ok(())
    })
}

pub(super) fn disable() -> Result<()> {
    let session = Session::open(false)?;
    session.transaction(|| session.delete_filters())?;
    // Empty containers are harmless; an open allowance keeps them until it ends.
    // SAFETY: keys live across the calls.
    unsafe {
        FwpmSubLayerDeleteByKey0(session.0, &GUID::from_u128(SUBLAYER_KEY));
        FwpmProviderDeleteByKey0(session.0, &GUID::from_u128(PROVIDER_KEY));
    }
    Ok(())
}

/// Whether any of the blocking filters exists.
pub(super) fn installed() -> Result<bool> {
    let session = Session::open(false)?;
    for (index, rule) in standing_rules().into_iter().enumerate() {
        if rule.permit {
            continue;
        }
        let key = GUID::from_u128(filter_key(index));
        let mut found: *mut FWPM_FILTER0 = std::ptr::null_mut();
        // SAFETY: the handle is open; `found` receives an allocation we free.
        let code = unsafe { FwpmFilterGetByKey0(session.0, &key, &mut found) };
        if code == ERROR_SUCCESS.0 {
            let mut ptr = found.cast::<std::ffi::c_void>();
            unsafe { FwpmFreeMemory0(&mut ptr) };
            return Ok(true);
        }
        ensure!(
            code == FILTER_NOT_FOUND,
            "cannot read the strict mode filters (WFP 0x{code:08X})"
        );
    }
    Ok(false)
}

fn adapter_luid(name: &str) -> Result<u64> {
    let alias = wide(name);
    let mut luid = NET_LUID_LH::default();
    // SAFETY: `alias` is NUL-terminated and `luid` is writable.
    let code = unsafe { ConvertInterfaceAliasToLuid(PCWSTR(alias.as_ptr()), &mut luid) };
    ensure!(code == ERROR_SUCCESS, "adapter {name} not found");
    // SAFETY: every bit pattern of the union is a valid u64.
    Ok(unsafe { luid.Value })
}

/// Private and link-local destinations, which never go through the adapter.
const LOCAL_V4: [([u8; 4], u8); 6] = [
    ([10, 0, 0, 0], 8),
    ([172, 16, 0, 0], 12),
    ([192, 168, 0, 0], 16),
    ([169, 254, 0, 0], 16),
    ([224, 0, 0, 0], 4),
    ([255, 255, 255, 255], 32),
];

pub(super) fn allow(scope: &Scope) -> Result<Session> {
    let session = Session::open(true)?;
    let permit = |v6| NewFilter {
        v6,
        permit: true,
        weight: WEIGHT_ALLOW,
        flags: FWPM_FILTER_FLAGS(0),
        key: None,
    };
    session.transaction(|| {
        match scope {
            Scope::Everything => {
                for v6 in [false, true] {
                    add(&session, permit(v6), Values::default())?;
                }
            }
            Scope::Adapter { name, ipv6 } => {
                let luid = adapter_luid(name)?;
                for v6 in [false, true].into_iter().filter(|v6| *ipv6 || !v6) {
                    let mut values = Values::default();
                    values.interface(luid);
                    add(&session, permit(v6), values)?;
                }
                let mut values = Values::default();
                for (addr, prefix) in LOCAL_V4 {
                    values.remote_v4(addr, prefix);
                }
                add(&session, permit(false), values)?;
                let mut values = Values::default();
                for (first, prefix) in [(0xfc00, 7), (0xfe80, 10), (0xff00, 8)] {
                    values.remote_v6(first, prefix, 0);
                }
                add(&session, permit(true), values)?;
            }
            Scope::Resolver => {
                for v6 in [false, true] {
                    for protocol in [6, 17] {
                        let mut values = Values::default();
                        values.protocol(protocol);
                        values.port(FWPM_CONDITION_IP_REMOTE_PORT, 53);
                        add(&session, permit(v6), values)?;
                    }
                }
            }
        }
        Ok(())
    })?;
    Ok(session)
}
