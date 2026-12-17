//! Windows Native WLAN API backend (`wlanapi.dll`) via `windows-sys`.
//!
//! Real code path: `WlanOpenHandle` -> `WlanEnumInterfaces` ->
//! `WlanGetAvailableNetworkList` (with profiles) for signal/visibility, and
//! `WlanConnect` with `wlan_connection_mode_profile` for reconnect to a
//! *saved* profile. `WlanDisconnect` ends an association. No profile is ever
//! created, changed or deleted: no password is read or written, and no OS or
//! persistent network policy is modified.

use super::backend::{bounded_adapter, BackendCapabilities, WifiBackend};
use super::model::{
    ActionOutcome, AdapterSnapshot, AdapterState, SavedNetwork, SignalQuality, UnavailableReason,
    WifiSnapshot,
};
mod ids;

use ids::{guid_key, parse_guid, valid_profile_name};
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::NetworkManagement::WiFi;
use windows_sys::Win32::NetworkManagement::WiFi::{
    dot11_BSS_type_infrastructure, wlan_connection_mode_profile, WLAN_AVAILABLE_NETWORK,
    WLAN_CONNECTION_PARAMETERS, WLAN_INTERFACE_INFO_LIST,
};
/// WLAN_INTERFACE_STATE values (windows-sys exports them as lowercase consts).
const STATE_CONNECTED: i32 = WiFi::wlan_interface_state_connected;
const STATE_DISCONNECTED: i32 = WiFi::wlan_interface_state_disconnected;

const ERROR_SUCCESS: u32 = 0;
const WLAN_HAS_PROFILE: u32 = WiFi::WLAN_AVAILABLE_NETWORK_HAS_PROFILE;

/// Decode a fixed UTF-16 buffer into a bounded Rust string.
fn utf16(buf: &[u16]) -> String {
    let end = buf.iter().position(|&u| u == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// Owns the WLAN client handle; always closes it, including on error paths.
struct Client(HANDLE);

impl Client {
    fn open() -> Result<Self, UnavailableReason> {
        let mut handle: HANDLE = std::ptr::null_mut();
        let mut negotiated = 0u32;
        // WLAN_CLIENT_VERSION_V2 (2) is available on Windows Vista SP2 / Win7+.
        let code =
            unsafe { WiFi::WlanOpenHandle(2, std::ptr::null(), &mut negotiated, &mut handle) };
        if code != ERROR_SUCCESS {
            return Err(map_code(code));
        }
        Ok(Self(handle))
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                WiFi::WlanCloseHandle(self.0, std::ptr::null());
            }
        }
    }
}

fn map_code(code: u32) -> UnavailableReason {
    match code {
        // ERROR_ACCESS_DENIED (5), ERROR_INVALID_HANDLE (6) and
        // ERROR_SERVICE_NOT_ACTIVE (1062) all mean no usable WLAN session.
        0x8007_0001 | 5 | 6 | 1062 => UnavailableReason::AccessDenied,
        // WLAN service cannot start / interface not found / bad parameter.
        0x8007_0002 | 0x8007_0008 | 87 => UnavailableReason::NoAdapter,
        0x8007_000B => UnavailableReason::AdapterDisabled,
        0x8007_000A => UnavailableReason::Timeout,
        _ => UnavailableReason::ConnectFailed,
    }
}

/// Windows declares a single trailing item in the ABI; the allocated buffer
/// contains `count` items. The allocation must remain live for the whole slice.
unsafe fn entries<'a, T>(first: *const T, count: usize) -> &'a [T] {
    // SAFETY: callers pass the first item and the count from the same WLAN allocation.
    unsafe { std::slice::from_raw_parts(first, count) }
}

/// Read-only snapshot of every wireless adapter and its saved networks.
fn snapshot_inner() -> Result<WifiSnapshot, UnavailableReason> {
    let client = Client::open()?;
    let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
    let code = unsafe { WiFi::WlanEnumInterfaces(client.0, std::ptr::null(), &mut list) };
    if code != ERROR_SUCCESS || list.is_null() {
        return Err(map_code(code));
    }
    let _guard = WlanMem(list as *const core::ffi::c_void);
    let count = unsafe { (*list).dwNumberOfItems } as usize;
    let mut adapters = Vec::new();
    // SAFETY: WlanEnumInterfaces returned this array; _guard owns the buffer.
    let entries = unsafe {
        entries(
            std::ptr::addr_of!((*list).InterfaceInfo).cast::<WiFi::WLAN_INTERFACE_INFO>(),
            count.min(super::MAX_ADAPTERS),
        )
    };
    for info in entries {
        let id = guid_key(&info.InterfaceGuid);
        let label = utf16(&info.strInterfaceDescription);
        let mut state = match info.isState {
            STATE_CONNECTED => AdapterState::Connected,
            STATE_DISCONNECTED => AdapterState::Disconnected,
            5..=7 => AdapterState::Connecting,
            _ => AdapterState::Unavailable(UnavailableReason::AdapterNotReady),
        };
        let networks = available_networks(&client, &info.InterfaceGuid).unwrap_or_else(|reason| {
            state = AdapterState::Unavailable(reason);
            Vec::new()
        });
        let connected_ssid = if state == AdapterState::Connected {
            connected_ssid(&client, &info.InterfaceGuid)
        } else {
            None
        };
        adapters.push(bounded_adapter(AdapterSnapshot {
            id,
            label,
            state,
            connected_ssid,
            networks,
        }));
    }
    let reason = if adapters.is_empty() {
        Some(UnavailableReason::NoAdapter)
    } else {
        None
    };
    Ok(WifiSnapshot { adapters, reason })
}

fn available_networks(
    client: &Client,
    guid: &GUID,
) -> Result<Vec<SavedNetwork>, UnavailableReason> {
    let mut list: *mut WiFi::WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
    // Exclude saved hidden profiles that were not seen by the adapter.
    const FLAGS: u32 = 0;
    let code = unsafe {
        WiFi::WlanGetAvailableNetworkList(client.0, guid, FLAGS, std::ptr::null(), &mut list)
    };
    if code != ERROR_SUCCESS || list.is_null() {
        return Err(map_code(code));
    }
    let _guard = WlanMem(list as *const core::ffi::c_void);
    let count = unsafe { (*list).dwNumberOfItems } as usize;
    let mut out = Vec::new();
    // SAFETY: WlanGetAvailableNetworkList owns a contiguous variable-sized array.
    let entries = unsafe {
        entries(
            std::ptr::addr_of!((*list).Network).cast::<WLAN_AVAILABLE_NETWORK>(),
            count.min(4096),
        )
    };
    let mut seen = std::collections::HashSet::new();
    for net in entries {
        let profile = utf16(&net.strProfileName);
        // Only networks with a saved profile can be reconnected safely; unknown
        // networks are ignored so we never prompt for or handle credentials.
        if !valid_profile_name(&profile)
            || net.dwFlags & WLAN_HAS_PROFILE == 0
            || net.bNetworkConnectable == 0
            || net.uNumberOfBssids == 0
            || !seen.insert(profile.clone())
        {
            continue;
        }
        let ssid_len = net.dot11Ssid.uSSIDLength as usize;
        let ssid = String::from_utf8_lossy(&net.dot11Ssid.ucSSID[..ssid_len.min(32)]).into_owned();
        out.push(SavedNetwork {
            id: profile,
            ssid,
            signal: SignalQuality::new(net.wlanSignalQuality),
            visible: true,
        });
    }
    Ok(out)
}

/// Query the SSID of the currently associated network via WlanQueryInterface.
fn connected_ssid(client: &Client, guid: &GUID) -> Option<String> {
    let mut data: *mut core::ffi::c_void = std::ptr::null_mut();
    let mut size = 0u32;
    let mut value_type = 0i32;
    let code = unsafe {
        WiFi::WlanQueryInterface(
            client.0,
            guid,
            WiFi::wlan_intf_opcode_current_connection,
            std::ptr::null(),
            &mut size,
            &mut data,
            &mut value_type,
        )
    };
    if code != ERROR_SUCCESS || data.is_null() {
        return None;
    }
    let _guard = WlanMem(data);
    if (size as usize) < std::mem::size_of::<WiFi::WLAN_CONNECTION_ATTRIBUTES>() {
        return None;
    }
    let conn = unsafe { &*(data as *const WiFi::WLAN_CONNECTION_ATTRIBUTES) };
    if conn.isState != STATE_CONNECTED {
        return None;
    }
    let ssid = &conn.wlanAssociationAttributes.dot11Ssid;
    let len = ssid.uSSIDLength as usize;
    Some(String::from_utf8_lossy(&ssid.ucSSID[..len.min(32)]).into_owned())
}

/// Reconnect to a saved profile. `network_id` is validated on read: only the
/// profile name from a prior snapshot is accepted, never free-form input here.
fn connect_saved(adapter_id: &str, network_id: &str) -> ActionOutcome {
    if !valid_profile_name(network_id) {
        return ActionOutcome::Failed(UnavailableReason::ProfileMissing);
    }
    let guid = match parse_guid(adapter_id) {
        Some(g) => g,
        None => return ActionOutcome::Failed(UnavailableReason::NoAdapter),
    };
    let client = match Client::open() {
        Ok(c) => c,
        Err(r) => return ActionOutcome::Failed(r),
    };
    let networks = match available_networks(&client, &guid) {
        Ok(list) => list,
        Err(reason) => return ActionOutcome::Failed(reason),
    };
    if !networks.iter().any(|n| n.id == network_id) {
        return ActionOutcome::Failed(UnavailableReason::ProfileMissing);
    }
    let wide: Vec<u16> = network_id
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let bss: WiFi::DOT11_BSS_TYPE = dot11_BSS_type_infrastructure;
    let params = WLAN_CONNECTION_PARAMETERS {
        wlanConnectionMode: wlan_connection_mode_profile,
        strProfile: wide.as_ptr(),
        pDot11Ssid: std::ptr::null_mut(),
        pDesiredBssidList: std::ptr::null_mut(),
        dot11BssType: bss,
        dwFlags: 0,
    };
    let code = unsafe { WiFi::WlanConnect(client.0, &guid, &params, std::ptr::null()) };
    if code == ERROR_SUCCESS {
        ActionOutcome::Accepted
    } else {
        ActionOutcome::Failed(map_code(code))
    }
}

fn disconnect(adapter_id: &str) -> ActionOutcome {
    let guid = match parse_guid(adapter_id) {
        Some(g) => g,
        None => return ActionOutcome::Failed(UnavailableReason::NoAdapter),
    };
    let client = match Client::open() {
        Ok(c) => c,
        Err(r) => return ActionOutcome::Failed(r),
    };
    let code = unsafe { WiFi::WlanDisconnect(client.0, &guid, std::ptr::null()) };
    if code == ERROR_SUCCESS {
        ActionOutcome::Accepted
    } else {
        ActionOutcome::Failed(map_code(code))
    }
}

/// RAII wrapper that frees memory allocated by any `Wlan*` call.
struct WlanMem(*const core::ffi::c_void);

impl Drop for WlanMem {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                WiFi::WlanFreeMemory(self.0);
            }
        }
    }
}

pub(crate) struct WindowsBackend;

impl WifiBackend for WindowsBackend {
    fn capabilities(&self) -> BackendCapabilities {
        BackendCapabilities {
            list: true,
            connect_saved: true,
            disconnect: true,
            backend: "windows-wlanapi",
        }
    }

    fn snapshot(&self) -> Result<WifiSnapshot, UnavailableReason> {
        snapshot_inner()
    }

    fn connect_saved(&self, adapter_id: &str, network_id: &str) -> ActionOutcome {
        connect_saved(adapter_id, network_id)
    }

    fn disconnect(&self, adapter_id: &str) -> ActionOutcome {
        disconnect(adapter_id)
    }
}

#[cfg(test)]
mod tests {
    use super::map_code;
    use crate::wifi::UnavailableReason;

    #[test]
    fn wlan_variable_length_arrays_include_the_second_adapter_and_network() {
        use super::WiFi::{WLAN_AVAILABLE_NETWORK, WLAN_INTERFACE_INFO};
        let mut adapters = [WLAN_INTERFACE_INFO::default(); 2];
        adapters[1].isState = super::STATE_CONNECTED;
        let mut nets = [WLAN_AVAILABLE_NETWORK::default(); 2];
        nets[1].wlanSignalQuality = 96;
        // SAFETY: these arrays have two initialized, contiguous elements.
        unsafe {
            let entries = super::entries(adapters.as_ptr(), 2);
            assert_eq!(entries[1].isState, super::STATE_CONNECTED);
            assert_eq!(super::entries(nets.as_ptr(), 2)[1].wlanSignalQuality, 96);
            assert!(super::entries(nets.as_ptr(), 0).is_empty());
        }
    }

    #[test]
    fn maps_wlan_codes_to_stable_reasons() {
        assert_eq!(map_code(5), UnavailableReason::AccessDenied);
        assert_eq!(map_code(0x8007_0002), UnavailableReason::NoAdapter);
        assert_eq!(map_code(0x8007_000B), UnavailableReason::AdapterDisabled);
        assert_eq!(map_code(0x8007_000A), UnavailableReason::Timeout);
    }
}
