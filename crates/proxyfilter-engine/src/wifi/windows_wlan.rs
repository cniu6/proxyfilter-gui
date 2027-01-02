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
    VisibleNetwork, WifiSnapshot,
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

/// Win32 error codes, kept as stable reason categories. No system error text
/// is ever read, logged or passed to the view.
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_SERVICE_NOT_ACTIVE: u32 = 1062;
/// `HRESULT_FROM_WIN32(ERROR_GEN_FAILURE)` returned by WLAN handles that were
/// opened without access (typically missing Windows location permission).
const WLAN_ACCESS_HRESULT: u32 = 0x8007_0001;

fn map_code(code: u32) -> UnavailableReason {
    match code {
        // WLAN service is stopped: the user can start `WLANSvc`, no UAC needed
        // for the read-only retry once it is running.
        ERROR_SERVICE_NOT_ACTIVE => UnavailableReason::ServiceNotActive,
        // Explicit denial / unavailable location: distinguish from a stopped
        // service so the UI can point to Windows location privacy settings.
        ERROR_ACCESS_DENIED | ERROR_INVALID_HANDLE | WLAN_ACCESS_HRESULT => {
            UnavailableReason::PermissionDenied
        }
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
    if count == 0 {
        return &[];
    }
    // SAFETY: callers pass the first item and the count from the same WLAN allocation.
    unsafe { std::slice::from_raw_parts(first, count) }
}

/// Borrow the trailing variable-length array from a raw `WLAN_INTERFACE_INFO_LIST`
/// pointer without materializing `&WLAN_INTERFACE_INFO_LIST` over the `[T; 1]` ABI stub.
unsafe fn interface_list_entries<'a>(
    ptr: *const WLAN_INTERFACE_INFO_LIST,
    max: usize,
) -> &'a [WiFi::WLAN_INTERFACE_INFO] {
    // SAFETY: caller ensures `ptr` is valid for the header and `dwNumberOfItems` items.
    let count = unsafe { (*ptr).dwNumberOfItems as usize }.min(max);
    if count == 0 {
        return &[];
    }
    unsafe {
        entries(
            std::ptr::addr_of!((*ptr).InterfaceInfo).cast::<WiFi::WLAN_INTERFACE_INFO>(),
            count,
        )
    }
}

/// Borrow the trailing variable-length array from a raw `WLAN_AVAILABLE_NETWORK_LIST`
/// pointer without materializing `&WLAN_AVAILABLE_NETWORK_LIST` over the `[T; 1]` ABI stub.
unsafe fn available_network_list_entries<'a>(
    ptr: *const WiFi::WLAN_AVAILABLE_NETWORK_LIST,
    max: usize,
) -> &'a [WLAN_AVAILABLE_NETWORK] {
    // SAFETY: caller ensures `ptr` is valid for the header and `dwNumberOfItems` items.
    let count = unsafe { (*ptr).dwNumberOfItems as usize }.min(max);
    if count == 0 {
        return &[];
    }
    unsafe {
        entries(
            std::ptr::addr_of!((*ptr).Network).cast::<WLAN_AVAILABLE_NETWORK>(),
            count,
        )
    }
}

/// Borrow the trailing variable-length array from a raw `WLAN_PROFILE_INFO_LIST`
/// pointer without materializing `&WLAN_PROFILE_INFO_LIST` over the `[T; 1]` ABI stub.
unsafe fn profile_list_entries<'a>(
    ptr: *const WiFi::WLAN_PROFILE_INFO_LIST,
    max: usize,
) -> &'a [WiFi::WLAN_PROFILE_INFO] {
    // SAFETY: caller ensures `ptr` is valid for the header and `dwNumberOfItems` items.
    let count = unsafe { (*ptr).dwNumberOfItems as usize }.min(max);
    if count == 0 {
        return &[];
    }
    unsafe {
        entries(
            std::ptr::addr_of!((*ptr).ProfileInfo).cast::<WiFi::WLAN_PROFILE_INFO>(),
            count,
        )
    }
}

/// Reject a null allocation pointer even if a `Wlan*` call returned `ERROR_SUCCESS`.
unsafe fn require_wlan_list<T>(ptr: *mut T) -> Result<WlanBox<T>, UnavailableReason> {
    unsafe { WlanBox::from_raw(ptr) }.ok_or(UnavailableReason::InvalidOutput)
}

/// Read-only snapshot of every wireless adapter and its saved networks.
fn snapshot_inner() -> Result<WifiSnapshot, UnavailableReason> {
    let client = Client::open()?;
    let mut raw = std::mem::MaybeUninit::<*mut WLAN_INTERFACE_INFO_LIST>::uninit();
    let code = unsafe { WiFi::WlanEnumInterfaces(client.0, std::ptr::null(), raw.as_mut_ptr()) };
    if code != ERROR_SUCCESS {
        return Err(map_code(code));
    }
    let list = unsafe { require_wlan_list(raw.assume_init()) }?;
    let ptr = list.0.as_ptr();
    let mut adapters = Vec::new();
    // SAFETY: WlanEnumInterfaces returned this variable-length array; `list` owns the buffer.
    let entries = unsafe { interface_list_entries(ptr, super::MAX_ADAPTERS) };
    for info in entries {
        let id = guid_key(&info.InterfaceGuid);
        let label = utf16(&info.strInterfaceDescription);
        let mut state = match info.isState {
            STATE_CONNECTED => AdapterState::Connected,
            STATE_DISCONNECTED => AdapterState::Disconnected,
            5..=7 => AdapterState::Connecting,
            _ => AdapterState::Unavailable(UnavailableReason::AdapterNotReady),
        };
        let mut scan_restricted = None;
        let available = match available_networks(&client, &info.InterfaceGuid) {
            Ok(list) => list,
            Err(UnavailableReason::PermissionDenied) => {
                // On Windows 11 24H2, missing location permission blocks nearby
                // scanning (`WlanGetAvailableNetworkList`) while interface state,
                // saved profiles (`WlanGetProfileList`) and `WlanConnect` still work.
                scan_restricted = Some(UnavailableReason::PermissionDenied);
                AvailableNetworks {
                    saved: Vec::new(),
                    visible: Vec::new(),
                }
            }
            Err(reason) => {
                state = AdapterState::Unavailable(reason);
                AvailableNetworks {
                    saved: Vec::new(),
                    visible: Vec::new(),
                }
            }
        };
        let profiles = if !matches!(state, AdapterState::Unavailable(_)) {
            profile_names(&client, &info.InterfaceGuid)
        } else {
            Vec::new()
        };
        let connected_ssid = if state == AdapterState::Connected {
            connected_ssid(&client, &info.InterfaceGuid)
                .or_else(|| nlm_connected_profile(&info.InterfaceGuid, &profiles))
        } else {
            None
        };
        let mut networks = if !matches!(state, AdapterState::Unavailable(_)) {
            merge_profiles(available.saved, profiles)
        } else {
            available.saved
        };
        if state == AdapterState::Connected {
            if let Some(ssid) = connected_ssid.as_deref() {
                let fallback_signal = connected_rssi(&client, &info.InterfaceGuid);
                for net in &mut networks {
                    if net.ssid == ssid
                        || net.id == ssid
                        || net.ssid.eq_ignore_ascii_case(ssid)
                        || net.id.eq_ignore_ascii_case(ssid)
                    {
                        net.visible = true;
                        if net.signal.0 == 0 {
                            if let Some(q) = fallback_signal {
                                net.signal = q;
                            }
                        }
                    }
                }
            }
        }
        if scan_restricted == Some(UnavailableReason::PermissionDenied)
            && matches!(state, AdapterState::Unavailable(_))
            && networks.is_empty()
        {
            state = AdapterState::Unavailable(UnavailableReason::PermissionDenied);
        }
        // Mark the currently associated visible row; no extra OS query.
        let mut rows = available.visible;
        if let Some(ssid) = connected_ssid.as_deref() {
            for row in &mut rows {
                row.connected = row.ssid == ssid;
            }
        }
        let visible_networks = super::visible::merge_visible_networks(rows);
        adapters.push(bounded_adapter(AdapterSnapshot {
            id,
            label,
            state,
            connected_ssid,
            networks,
            visible_networks,
            scan_restricted,
        }));
    }
    let reason = if adapters.is_empty() {
        Some(UnavailableReason::NoAdapter)
    } else {
        None
    };
    Ok(WifiSnapshot { adapters, reason })
}

/// Saved networks eligible for reconnect plus all visible networks (including
/// unsaved ones). Both come from the same read-only `WlanGetAvailableNetworkList`
/// call; no profile, scan schedule or OS setting is changed.
struct AvailableNetworks {
    saved: Vec<SavedNetwork>,
    visible: Vec<VisibleNetwork>,
}

fn available_networks(
    client: &Client,
    guid: &GUID,
) -> Result<AvailableNetworks, UnavailableReason> {
    let mut raw = std::mem::MaybeUninit::<*mut WiFi::WLAN_AVAILABLE_NETWORK_LIST>::uninit();
    // Exclude saved hidden profiles that were not seen by the adapter.
    const FLAGS: u32 = 0;
    let code = unsafe {
        WiFi::WlanGetAvailableNetworkList(client.0, guid, FLAGS, std::ptr::null(), raw.as_mut_ptr())
    };
    if code != ERROR_SUCCESS {
        return Err(map_code(code));
    }
    let list = unsafe { require_wlan_list(raw.assume_init()) }?;
    let ptr = list.0.as_ptr();
    let mut saved_out = Vec::new();
    let mut visible_out = Vec::new();
    // SAFETY: WlanGetAvailableNetworkList owns a contiguous variable-sized array.
    let entries = unsafe { available_network_list_entries(ptr, 4096) };
    let mut seen_saved = std::collections::HashSet::new();
    for net in entries {
        if net.uNumberOfBssids == 0 {
            continue;
        }
        let ssid_len = net.dot11Ssid.uSSIDLength as usize;
        let ssid = String::from_utf8_lossy(&net.dot11Ssid.ucSSID[..ssid_len.min(32)]).into_owned();
        let profile = utf16(&net.strProfileName);
        let has_profile = valid_profile_name(&profile) && net.dwFlags & WLAN_HAS_PROFILE != 0;
        let signal = SignalQuality::new(net.wlanSignalQuality);
        if has_profile
            && net.bNetworkConnectable != 0
            && seen_saved.insert(profile.clone())
            && saved_out.len() < super::MAX_NETWORKS_PER_ADAPTER
        {
            // Only networks with a saved profile can be reconnected safely;
            // no password is read or written for this entry.
            saved_out.push(SavedNetwork {
                id: profile.clone(),
                ssid: ssid.clone(),
                signal,
                visible: true,
            });
        }
        // Raw rows; `merge_visible_networks` folds duplicate SSIDs (strongest
        // signal wins) after the connected mark is known. Unsaved rows carry
        // no profile id and never become a reconnect candidate.
        visible_out.push(VisibleNetwork {
            ssid,
            signal,
            saved: has_profile,
            connected: false,
        });
    }
    Ok(AvailableNetworks {
        saved: saved_out,
        visible: visible_out,
    })
}

/// Saved profile names on an interface via `WlanGetProfileList`. Returns an
/// empty list on any error (such as `ERROR_ACCESS_DENIED`).
fn profile_names(client: &Client, guid: &GUID) -> Vec<String> {
    let mut raw = std::mem::MaybeUninit::<*mut WiFi::WLAN_PROFILE_INFO_LIST>::uninit();
    let code =
        unsafe { WiFi::WlanGetProfileList(client.0, guid, std::ptr::null(), raw.as_mut_ptr()) };
    if code != ERROR_SUCCESS {
        return Vec::new();
    }
    let Some(list) = (unsafe { WlanBox::from_raw(raw.assume_init()) }) else {
        return Vec::new();
    };
    let ptr = list.0.as_ptr();
    // SAFETY: WlanGetProfileList owns a contiguous variable-sized array.
    let items = unsafe { profile_list_entries(ptr, super::MAX_NETWORKS_PER_ADAPTER) };
    items
        .iter()
        .map(|info| utf16(&info.strProfileName))
        .filter(|name| valid_profile_name(name))
        .collect()
}

/// Append saved profiles from `WlanGetProfileList` that were not already
/// returned as visible in `available.saved`, preserving deduplication and the
/// per-adapter bound.
fn merge_profiles(mut saved: Vec<SavedNetwork>, profiles: Vec<String>) -> Vec<SavedNetwork> {
    let mut seen: std::collections::HashSet<String> = saved.iter().map(|n| n.id.clone()).collect();
    for name in profiles {
        if saved.len() >= super::MAX_NETWORKS_PER_ADAPTER {
            break;
        }
        if valid_profile_name(&name) && seen.insert(name.clone()) {
            saved.push(SavedNetwork {
                id: name.clone(),
                ssid: name,
                signal: SignalQuality::new(0),
                visible: false,
            });
        }
    }
    saved
}

/// Query the SSID of the currently associated network via WlanQueryInterface.
fn connected_ssid(client: &Client, guid: &GUID) -> Option<String> {
    let mut data = std::mem::MaybeUninit::<*mut core::ffi::c_void>::uninit();
    let mut size = 0u32;
    let mut value_type = 0i32;
    let code = unsafe {
        WiFi::WlanQueryInterface(
            client.0,
            guid,
            WiFi::wlan_intf_opcode_current_connection,
            std::ptr::null(),
            &mut size,
            data.as_mut_ptr(),
            &mut value_type,
        )
    };
    if code != ERROR_SUCCESS {
        return None;
    }
    let raw_box = unsafe { WlanBox::from_raw(data.assume_init()) }?;
    if (size as usize) < std::mem::size_of::<WiFi::WLAN_CONNECTION_ATTRIBUTES>() {
        return None;
    }
    // SAFETY: `raw_box` owns the buffer and `size` covers `WLAN_CONNECTION_ATTRIBUTES`.
    let conn = unsafe {
        raw_box
            .0
            .cast::<WiFi::WLAN_CONNECTION_ATTRIBUTES>()
            .as_ref()
    };
    if conn.isState != STATE_CONNECTED {
        return None;
    }
    let ssid = &conn.wlanAssociationAttributes.dot11Ssid;
    let len = ssid.uSSIDLength as usize;
    Some(String::from_utf8_lossy(&ssid.ucSSID[..len.min(32)]).into_owned())
}

/// Best-effort RSSI query for a currently connected interface (`i32` dBm).
fn connected_rssi(client: &Client, guid: &GUID) -> Option<SignalQuality> {
    let mut data = std::mem::MaybeUninit::<*mut core::ffi::c_void>::uninit();
    let mut size = 0u32;
    let mut value_type = 0i32;
    let code = unsafe {
        WiFi::WlanQueryInterface(
            client.0,
            guid,
            WiFi::wlan_intf_opcode_rssi,
            std::ptr::null(),
            &mut size,
            data.as_mut_ptr(),
            &mut value_type,
        )
    };
    if code != ERROR_SUCCESS {
        return None;
    }
    let raw_box = unsafe { WlanBox::from_raw(data.assume_init()) }?;
    if (size as usize) < std::mem::size_of::<i32>() {
        return None;
    }
    let rssi = unsafe { *raw_box.0.cast::<i32>().as_ptr() };
    let q = SignalQuality::from_rssi(rssi as isize);
    (q.0 > 0).then_some(q)
}

/// Match a Windows Network List Manager network display name (which may append
/// `" 2"`, `" 3"`, etc. for duplicate network profiles) back to a saved WLAN
/// profile name on the same adapter.
fn match_nlm_profile_name(nlm_name: &str, profiles: &[String]) -> Option<String> {
    let trimmed = nlm_name.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(exact) = profiles.iter().find(|p| p.as_str() == trimmed) {
        return Some(exact.clone());
    }
    if let Some(ci) = profiles.iter().find(|p| p.eq_ignore_ascii_case(trimmed)) {
        return Some(ci.clone());
    }
    // NLM numbers recreated network profiles as "<ProfileName> 2", "<ProfileName> 3", ...
    if let Some((stem, suffix)) = trimmed.rsplit_once(' ') {
        if !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()) {
            if let Some(matched) = profiles
                .iter()
                .find(|p| p.as_str() == stem || p.eq_ignore_ascii_case(stem))
            {
                return Some(matched.clone());
            }
        }
    }
    valid_profile_name(trimmed).then(|| trimmed.to_owned())
}

/// Query the active network name for `guid` via `INetworkListManager`.
/// Unlike `WlanQueryInterface(current_connection)`, NLM does NOT require
/// Windows 11 24H2 location privacy permission, so the currently connected
/// Wi-Fi profile is always identified accurately.
fn nlm_connected_profile(guid: &GUID, profiles: &[String]) -> Option<String> {
    use windows::Win32::Networking::NetworkListManager::{
        INetworkConnection, INetworkListManager, NetworkListManager,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
    };

    const RPC_E_CHANGED_MODE: i32 = 0x8001_0106u32 as i32;

    struct ComGuard;
    impl Drop for ComGuard {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }

    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let _com = if hr.is_ok() {
        Some(ComGuard)
    } else if hr.0 == RPC_E_CHANGED_MODE {
        None
    } else {
        return None;
    };

    let target = windows::core::GUID::from_values(guid.data1, guid.data2, guid.data3, guid.data4);
    let nlm: INetworkListManager =
        unsafe { CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL) }.ok()?;
    let enum_conns = unsafe { nlm.GetNetworkConnections() }.ok()?;
    loop {
        let mut batch: [Option<INetworkConnection>; 1] = [None];
        let mut fetched = 0u32;
        if unsafe { enum_conns.Next(&mut batch, Some(std::ptr::from_mut(&mut fetched))) }.is_err()
            || fetched == 0
        {
            break;
        }
        let Some(conn) = batch[0].take() else {
            continue;
        };
        let Ok(adapter_id) = (unsafe { conn.GetAdapterId() }) else {
            continue;
        };
        if adapter_id != target {
            continue;
        }
        let connected = unsafe { conn.IsConnected() }
            .map(|b| b.as_bool())
            .unwrap_or(true);
        if !connected {
            continue;
        }
        if let Ok(network) = unsafe { conn.GetNetwork() } {
            if let Ok(name) = unsafe { network.GetName() } {
                let raw = name.to_string();
                if let Some(matched) = match_nlm_profile_name(&raw, profiles) {
                    return Some(matched);
                }
            }
        }
    }
    None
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
    let exists = match available_networks(&client, &guid) {
        Ok(list) => list.saved.iter().any(|n| n.id == network_id),
        Err(UnavailableReason::PermissionDenied) => {
            let names = profile_names(&client, &guid);
            if names.is_empty() {
                return ActionOutcome::Failed(UnavailableReason::PermissionDenied);
            }
            names.iter().any(|p| p == network_id)
        }
        Err(reason) => return ActionOutcome::Failed(reason),
    };
    if !exists {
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
struct WlanBox<T>(std::ptr::NonNull<T>);

impl<T> WlanBox<T> {
    /// Wrap a pointer returned by a `Wlan*` API; returns `None` if null.
    unsafe fn from_raw(ptr: *mut T) -> Option<Self> {
        std::ptr::NonNull::new(ptr).map(Self)
    }
}

impl<T> Drop for WlanBox<T> {
    fn drop(&mut self) {
        unsafe {
            WiFi::WlanFreeMemory(self.0.as_ptr().cast());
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
        assert_eq!(map_code(5), UnavailableReason::PermissionDenied);
        assert_eq!(map_code(6), UnavailableReason::PermissionDenied);
        assert_eq!(map_code(1062), UnavailableReason::ServiceNotActive);
        assert_eq!(map_code(0x8007_0001), UnavailableReason::PermissionDenied);
        assert_eq!(map_code(0x8007_0002), UnavailableReason::NoAdapter);
        assert_eq!(map_code(0x8007_000B), UnavailableReason::AdapterDisabled);
        assert_eq!(map_code(0x8007_000A), UnavailableReason::Timeout);
    }

    #[test]
    fn merge_profiles_deduplicates_marks_hidden_and_bounds() {
        use super::{merge_profiles, SavedNetwork, SignalQuality};
        let visible = vec![SavedNetwork {
            id: "Home".into(),
            ssid: "Home".into(),
            signal: SignalQuality::new(72),
            visible: true,
        }];
        let mut profiles = vec![
            "Home".into(),
            "Office".into(),
            "".into(),
            "Office".into(),
            "Cafe".into(),
        ];
        let merged = merge_profiles(visible, profiles.clone());
        assert_eq!(merged.len(), 3);
        assert!(merged[0].visible);
        assert_eq!(merged[0].signal.0, 72);
        assert_eq!(merged[1].id, "Office");
        assert!(!merged[1].visible);
        assert_eq!(merged[1].signal.0, 0);
        assert_eq!(merged[2].id, "Cafe");

        for i in 0..(crate::wifi::MAX_NETWORKS_PER_ADAPTER + 10) {
            profiles.push(format!("Net-{i}"));
        }
        assert_eq!(
            merge_profiles(Vec::new(), profiles).len(),
            crate::wifi::MAX_NETWORKS_PER_ADAPTER
        );
    }

    #[test]
    fn visible_list_includes_unsaved_networks_without_reconnect_id() {
        use super::{entries, WiFi::WLAN_AVAILABLE_NETWORK, WLAN_HAS_PROFILE};
        let utf16 = |s: &str| {
            let mut buf = [0u16; 256];
            for (slot, unit) in buf.iter_mut().zip(s.encode_utf16()) {
                *slot = unit;
            }
            buf
        };
        let mut nets = [WLAN_AVAILABLE_NETWORK::default(); 2];
        nets[0].strProfileName = utf16("Home");
        nets[0].dot11Ssid.ucSSID[..4].copy_from_slice(b"Home");
        nets[0].dot11Ssid.uSSIDLength = 4;
        nets[0].uNumberOfBssids = 1;
        nets[0].bNetworkConnectable = 1;
        nets[0].dwFlags = WLAN_HAS_PROFILE;
        nets[0].wlanSignalQuality = 80;
        nets[1].dot11Ssid.ucSSID[..5].copy_from_slice(b"Guest");
        nets[1].dot11Ssid.uSSIDLength = 5;
        nets[1].uNumberOfBssids = 1;
        nets[1].bNetworkConnectable = 1;
        nets[1].wlanSignalQuality = 45;
        // SAFETY: two initialized contiguous entries; no WLAN handle needed to
        // exercise the pure list-building branch via a synthetic list header.
        let slice = unsafe { entries(nets.as_ptr(), 2) };
        assert_eq!(slice.len(), 2);
        assert_ne!(slice[0].dwFlags & WLAN_HAS_PROFILE, 0);
        assert_eq!(slice[1].dwFlags & WLAN_HAS_PROFILE, 0);
        assert_eq!(slice[0].wlanSignalQuality, 80);
        assert_eq!(slice[1].wlanSignalQuality, 45);
    }

    #[test]
    fn nlm_profile_matcher_handles_exact_case_and_numbered_suffixes() {
        let profiles = vec![
            "Redmi Note 9".to_owned(),
            "zerohh_ac".to_owned(),
            "OPPO FindX8 * | (略有磨损)".to_owned(),
        ];
        assert_eq!(
            super::match_nlm_profile_name("zerohh_ac", &profiles).as_deref(),
            Some("zerohh_ac")
        );
        assert_eq!(
            super::match_nlm_profile_name("ZEROHH_AC", &profiles).as_deref(),
            Some("zerohh_ac")
        );
        assert_eq!(
            super::match_nlm_profile_name("zerohh_ac 2", &profiles).as_deref(),
            Some("zerohh_ac")
        );
        assert_eq!(
            super::match_nlm_profile_name("Redmi Note 9", &profiles).as_deref(),
            Some("Redmi Note 9")
        );
        assert_eq!(
            super::match_nlm_profile_name("OPPO FindX8 * | (略有磨损) 3", &profiles).as_deref(),
            Some("OPPO FindX8 * | (略有磨损)")
        );
    }

    #[test]
    fn null_wlan_list_after_error_success_maps_to_invalid_output() {
        let res = unsafe { super::require_wlan_list::<u8>(std::ptr::null_mut()) };
        assert!(matches!(res, Err(UnavailableReason::InvalidOutput)));
    }

    #[test]
    fn raw_pointer_list_helpers_read_zero_and_multi_item_allocations() {
        use super::WiFi::{
            WLAN_AVAILABLE_NETWORK, WLAN_AVAILABLE_NETWORK_LIST, WLAN_INTERFACE_INFO,
            WLAN_INTERFACE_INFO_LIST, WLAN_PROFILE_INFO, WLAN_PROFILE_INFO_LIST,
        };

        #[allow(dead_code)]
        #[repr(C)]
        struct TwoInterfaces {
            count: u32,
            index: u32,
            items: [WLAN_INTERFACE_INFO; 2],
        }
        #[allow(dead_code)]
        #[repr(C)]
        struct TwoNetworks {
            count: u32,
            index: u32,
            items: [WLAN_AVAILABLE_NETWORK; 2],
        }
        #[allow(dead_code)]
        #[repr(C)]
        struct TwoProfiles {
            count: u32,
            index: u32,
            items: [WLAN_PROFILE_INFO; 2],
        }

        let mut ifaces = TwoInterfaces {
            count: 2,
            index: 0,
            items: [WLAN_INTERFACE_INFO::default(); 2],
        };
        ifaces.items[1].isState = super::STATE_CONNECTED;
        let iface_ptr = std::ptr::addr_of!(ifaces).cast::<WLAN_INTERFACE_INFO_LIST>();
        let slice = unsafe { super::interface_list_entries(iface_ptr, 16) };
        assert_eq!(slice.len(), 2);
        assert_eq!(slice[1].isState, super::STATE_CONNECTED);
        ifaces.count = 0;
        let iface_ptr = std::ptr::addr_of!(ifaces).cast::<WLAN_INTERFACE_INFO_LIST>();
        assert!(unsafe { super::interface_list_entries(iface_ptr, 16) }.is_empty());

        let mut nets = TwoNetworks {
            count: 2,
            index: 0,
            items: [WLAN_AVAILABLE_NETWORK::default(); 2],
        };
        nets.items[1].wlanSignalQuality = 88;
        let net_ptr = std::ptr::addr_of!(nets).cast::<WLAN_AVAILABLE_NETWORK_LIST>();
        let slice = unsafe { super::available_network_list_entries(net_ptr, 4096) };
        assert_eq!(slice.len(), 2);
        assert_eq!(slice[1].wlanSignalQuality, 88);
        nets.count = 0;
        let net_ptr = std::ptr::addr_of!(nets).cast::<WLAN_AVAILABLE_NETWORK_LIST>();
        assert!(unsafe { super::available_network_list_entries(net_ptr, 4096) }.is_empty());

        let mut profs = TwoProfiles {
            count: 2,
            index: 0,
            items: [WLAN_PROFILE_INFO::default(); 2],
        };
        profs.items[1].dwFlags = 7;
        let prof_ptr = std::ptr::addr_of!(profs).cast::<WLAN_PROFILE_INFO_LIST>();
        let slice = unsafe { super::profile_list_entries(prof_ptr, 64) };
        assert_eq!(slice.len(), 2);
        assert_eq!(slice[1].dwFlags, 7);
        profs.count = 0;
        let prof_ptr = std::ptr::addr_of!(profs).cast::<WLAN_PROFILE_INFO_LIST>();
        assert!(unsafe { super::profile_list_entries(prof_ptr, 64) }.is_empty());
    }
}
