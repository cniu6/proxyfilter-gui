//! Direct, minimal Objective-C runtime bindings for the public CoreWLAN API.
//! No third-party crate is needed. Every call is made on a background thread
//! inside a private autorelease pool; all returned Objective-C objects are
//! valid for the duration of the pool and are never persisted.
//!
//! Linking `CoreWLAN`, `CoreLocation` and `libobjc` is supplied by the system
//! on macOS. Only public selectors are used. No password is read or supplied;
//! `associateToNetwork:password:` always receives `nil`.

use super::{
    bounded_adapter, intersect_saved_with_visible, location_authorized, map_corewlan_error,
    visible_network_rows, ActionOutcome, AdapterSnapshot, AdapterState, UnavailableReason,
    WifiSnapshot,
};
use std::ffi::{c_char, c_void, CStr};
use std::ptr;

type Id = *mut c_void;
type Sel = *mut c_void;

#[link(name = "objc")]
extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Sel;
    fn objc_msgSend(receiver: Id, selector: Sel) -> Id;
}

#[link(name = "CoreWLAN", kind = "framework")]
extern "C" {}

#[link(name = "CoreLocation", kind = "framework")]
extern "C" {}

/// Upper bound when traversing `CWConfiguration.networkProfiles` or a CoreWLAN
/// scan `NSSet` (aligned with the Windows scan bound); final adapter snapshots
/// are still truncated to `MAX_NETWORKS_PER_ADAPTER` (64) by `bounded_adapter`.
const MAX_COLLECTION_NETWORKS: usize = 4096;
use super::valid_ssid_data_len;

fn class(name: &'static core::ffi::CStr) -> Option<Id> {
    let cls = unsafe { objc_getClass(name.as_ptr()) };
    (!cls.is_null()).then_some(cls)
}

fn sel(name: &'static core::ffi::CStr) -> Sel {
    unsafe { sel_registerName(name.as_ptr()) }
}

unsafe fn send_id(receiver: Id, selector: Sel) -> Id {
    objc_msgSend(receiver, selector)
}

unsafe fn send_id_arg(receiver: Id, selector: Sel, arg: Id) -> Id {
    let f: unsafe extern "C" fn(Id, Sel, Id) -> Id = std::mem::transmute(objc_msgSend as *const ());
    f(receiver, selector, arg)
}

unsafe fn send_id_index(receiver: Id, selector: Sel, index: usize) -> Id {
    let f: unsafe extern "C" fn(Id, Sel, usize) -> Id =
        std::mem::transmute(objc_msgSend as *const ());
    f(receiver, selector, index)
}

/// `includeHidden` uses Objective-C `BOOL` (`signed char` on macOS).
unsafe fn send_scan(receiver: Id, selector: Sel, ssid: Id) -> (Id, Id) {
    let f: unsafe extern "C" fn(Id, Sel, Id, i8, *mut Id) -> Id =
        std::mem::transmute(objc_msgSend as *const ());
    let mut error: Id = ptr::null_mut();
    let networks = f(receiver, selector, ssid, 0, &mut error);
    (networks, error)
}

unsafe fn send_associate(receiver: Id, selector: Sel, network: Id) -> (bool, Id) {
    let f: unsafe extern "C" fn(Id, Sel, Id, Id, *mut Id) -> i8 =
        std::mem::transmute(objc_msgSend as *const ());
    let mut error: Id = ptr::null_mut();
    let ok = f(receiver, selector, network, ptr::null_mut(), &mut error);
    (ok != 0, error)
}

unsafe fn send_bool(receiver: Id, selector: Sel) -> bool {
    let f: unsafe extern "C" fn(Id, Sel) -> i8 = std::mem::transmute(objc_msgSend as *const ());
    f(receiver, selector) != 0
}

unsafe fn send_isize(receiver: Id, selector: Sel) -> isize {
    let f: unsafe extern "C" fn(Id, Sel) -> isize = std::mem::transmute(objc_msgSend as *const ());
    f(receiver, selector)
}

unsafe fn send_usize(receiver: Id, selector: Sel) -> usize {
    let f: unsafe extern "C" fn(Id, Sel) -> usize = std::mem::transmute(objc_msgSend as *const ());
    f(receiver, selector)
}

unsafe fn send_void(receiver: Id, selector: Sel) {
    let f: unsafe extern "C" fn(Id, Sel) = std::mem::transmute(objc_msgSend as *const ());
    f(receiver, selector);
}

/// A per-call autorelease pool. The worker thread has no Cocoa event loop, so
/// without this every autoreleased Foundation object would leak until exit.
struct Pool(Option<Id>);

impl Pool {
    fn new() -> Self {
        let Some(pool_class) = class(c"NSAutoreleasePool") else {
            return Self(None);
        };
        let allocated = unsafe { send_id(pool_class, sel(c"alloc")) };
        let pool = unsafe { send_id(allocated, sel(c"init")) };
        Self((!pool.is_null()).then_some(pool))
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        if let Some(pool) = self.0 {
            unsafe {
                send_void(pool, sel(c"drain"));
            }
        }
    }
}

unsafe fn ns_string(obj: Id) -> Option<String> {
    if obj.is_null() {
        return None;
    }
    let bytes = objc_msgSend(obj, sel(c"UTF8String")) as *const c_char;
    if bytes.is_null() {
        return None;
    }
    Some(CStr::from_ptr(bytes).to_string_lossy().into_owned())
}

unsafe fn ns_data(obj: Id) -> Option<Vec<u8>> {
    if obj.is_null() {
        return Some(Vec::new());
    }
    let raw_len = send_usize(obj, sel(c"length"));
    if raw_len == 0 {
        return Some(Vec::new());
    }
    let len = valid_ssid_data_len(raw_len)?;
    let bytes = objc_msgSend(obj, sel(c"bytes")) as *const u8;
    if bytes.is_null() {
        return None;
    }
    Some(std::slice::from_raw_parts(bytes, len).to_vec())
}

unsafe fn data_from_bytes(bytes: &[u8]) -> Id {
    let Some(cls) = class(c"NSData") else {
        return ptr::null_mut();
    };
    let f: unsafe extern "C" fn(Id, Sel, *const c_void, usize) -> Id =
        std::mem::transmute(objc_msgSend as *const ());
    f(
        cls,
        sel(c"dataWithBytes:length:"),
        bytes.as_ptr().cast(),
        bytes.len(),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CollectionCall {
    SavedProfiles,
    ScannedNetworks,
    Interfaces,
}

/// Returns the selector used to sample the concrete collection. `allObjects`
/// means the collection is an NSSet and is converted before indexing.
pub(crate) fn collection_call_shape(call: CollectionCall) -> &'static str {
    match call {
        CollectionCall::SavedProfiles | CollectionCall::Interfaces => "objectAtIndex:",
        CollectionCall::ScannedNetworks => "allObjects",
    }
}

fn collection_limit(call: CollectionCall) -> usize {
    match call {
        CollectionCall::Interfaces => crate::wifi::MAX_ADAPTERS,
        CollectionCall::SavedProfiles | CollectionCall::ScannedNetworks => MAX_COLLECTION_NETWORKS,
    }
}

unsafe fn collection_objects(collection: Id, call: CollectionCall) -> Vec<Id> {
    if collection.is_null() {
        return Vec::new();
    }
    // Sampled concrete classes are represented here: NSOrderedSet for saved
    // profiles, NSSet for scan results and NSArray for interfaces. An NSSet has
    // no objectAtIndex:, so allObjects supplies an array to index.
    let first_selector = collection_call_shape(call);
    let array = if first_selector == "allObjects" {
        objc_msgSend(collection, sel(c"allObjects"))
    } else {
        collection
    };
    if array.is_null() {
        return Vec::new();
    }
    let count = send_usize(array, sel(c"count")).min(collection_limit(call));
    (0..count)
        .map(|i| send_id_index(array, sel(c"objectAtIndex:"), i))
        .filter(|id| !id.is_null())
        .collect()
}

/// Follow the Apple Cocoa `NSError **` contract: only inspect `error` when the
/// returned `NSSet *` is `nil`. A `(nil, nil)` result is a failed scan
/// (`InvalidOutput`), never an empty scan list.
fn scan_result_or_error(
    networks: Id,
    error: Id,
    decode_error: impl FnOnce(Id) -> UnavailableReason,
) -> Result<Id, UnavailableReason> {
    if networks.is_null() {
        return Err(if error.is_null() {
            UnavailableReason::InvalidOutput
        } else {
            decode_error(error)
        });
    }
    Ok(networks)
}

unsafe fn error_reason(error: Id) -> UnavailableReason {
    if error.is_null() {
        return UnavailableReason::InvalidOutput;
    }
    let code = send_isize(error, sel(c"code"));
    let domain = ns_string(objc_msgSend(error, sel(c"domain"))).unwrap_or_default();
    map_corewlan_error(code, domain == "CWErrorDomain")
}

/// Check Core Location without prompting. Status 3/4 are
/// authorizedAlways/authorizedWhenInUse; all other values are denied.
pub(super) fn location_authorization_status() -> isize {
    let _pool = Pool::new();
    let Some(cls) = class(c"CLLocationManager") else {
        return 2;
    };
    let status: unsafe extern "C" fn(Id, Sel) -> i32 =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    unsafe { status(cls, sel(c"authorizationStatus")) as isize }
}

/// Request Core Location authorization for Wi-Fi scanning.
/// - Authorized (3/4): returns `Granted`.
/// - NotDetermined (0): retains a `CLLocationManager` instance safely and
///   dispatches `requestWhenInUseAuthorization` asynchronously on the main
///   queue, returning `Prompted`.
/// - Denied/Restricted (or other non-authorized values): returns
///   `DeniedOpenSettings`.
pub fn request_location_authorization() -> crate::wifi::LocationRequestOutcome {
    use crate::wifi::LocationRequestOutcome;
    match location_authorization_status() {
        3 | 4 => LocationRequestOutcome::Granted,
        0 => {
            extern "C" {
                static _dispatch_main_q: u8;
                fn dispatch_async_f(
                    queue: *const c_void,
                    context: *mut c_void,
                    work: extern "C" fn(*mut c_void),
                );
            }
            extern "C" fn request_on_main(_: *mut c_void) {
                static MANAGER: std::sync::Mutex<usize> = std::sync::Mutex::new(0);
                let _pool = Pool::new();
                let mut guard = match MANAGER.lock() {
                    Ok(g) => g,
                    Err(e) => e.into_inner(),
                };
                if *guard == 0 {
                    let Some(cls) = class(c"CLLocationManager") else {
                        return;
                    };
                    // alloc/init returns a +1 owned instance that stays retained
                    // in `MANAGER` while the system permission prompt is active.
                    let allocated = unsafe { send_id(cls, sel(c"alloc")) };
                    if allocated.is_null() {
                        return;
                    }
                    let manager = unsafe { send_id(allocated, sel(c"init")) };
                    if manager.is_null() {
                        return;
                    }
                    *guard = manager as usize;
                }
                let manager = *guard as Id;
                unsafe {
                    send_void(manager, sel(c"requestWhenInUseAuthorization"));
                }
            }
            // SAFETY: `_dispatch_main_q` is the global main serial queue and
            // `request_on_main` ignores its null context pointer.
            unsafe {
                dispatch_async_f(
                    std::ptr::addr_of!(_dispatch_main_q).cast(),
                    ptr::null_mut(),
                    request_on_main,
                );
            }
            LocationRequestOutcome::Prompted
        }
        _ => LocationRequestOutcome::DeniedOpenSettings,
    }
}

fn wifi_client() -> Result<Id, UnavailableReason> {
    let cls = class(c"CWWiFiClient").ok_or(UnavailableReason::ToolMissing)?;
    let client = unsafe { objc_msgSend(cls, sel(c"sharedWiFiClient")) };
    (!client.is_null())
        .then_some(client)
        .ok_or(UnavailableReason::ToolMissing)
}

fn interface_by_name(name: &str) -> Result<Id, UnavailableReason> {
    let client = wifi_client()?;
    let wanted = std::ffi::CString::new(name).map_err(|_| UnavailableReason::InvalidOutput)?;
    // `interfaceWithName:` takes NSString; build one from UTF-8 bytes via
    // NSString's stringWithUTF8String: to avoid a third-party Foundation crate.
    let ns_string_cls = class(c"NSString").ok_or(UnavailableReason::ToolMissing)?;
    let f: unsafe extern "C" fn(Id, Sel, *const c_char) -> Id =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    let wanted_obj = unsafe {
        f(
            ns_string_cls,
            sel(c"stringWithUTF8String:"),
            wanted.as_ptr(),
        )
    };
    if wanted_obj.is_null() {
        return Err(UnavailableReason::InvalidOutput);
    }
    let interface = unsafe { send_id_arg(client, sel(c"interfaceWithName:"), wanted_obj) };
    (!interface.is_null())
        .then_some(interface)
        .ok_or(UnavailableReason::NoAdapter)
}

unsafe fn saved_profiles(interface: Id) -> Result<Vec<(String, Vec<u8>)>, UnavailableReason> {
    let config = objc_msgSend(interface, sel(c"configuration"));
    if config.is_null() {
        return Ok(Vec::new());
    }
    let profiles = objc_msgSend(config, sel(c"networkProfiles"));
    let mut out = Vec::new();
    // CWConfiguration.networkProfiles is an NSOrderedSet with objectAtIndex:.
    for profile in collection_objects(profiles, CollectionCall::SavedProfiles) {
        let text = ns_string(objc_msgSend(profile, sel(c"ssid")));
        let data = ns_data(objc_msgSend(profile, sel(c"ssidData")));
        if let Some(key) = super::resolve_profile_ssid_bytes(data, text.as_deref()) {
            // Display names can collide after lossy UTF-8 conversion. Bind only by the raw bytes.
            let id = key
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            out.push((id, key));
        }
    }
    Ok(out)
}

unsafe fn visible_networks(
    interface: Id,
    ssid: Option<&[u8]>,
) -> Result<Vec<(Vec<u8>, isize)>, UnavailableReason> {
    let filter = ssid
        .map(|bytes| unsafe { data_from_bytes(bytes) })
        .unwrap_or(ptr::null_mut());
    let (networks, error) = send_scan(
        interface,
        sel(c"scanForNetworksWithSSID:includeHidden:error:"),
        filter,
    );
    let networks = scan_result_or_error(networks, error, |err| unsafe { error_reason(err) })?;
    let mut out = Vec::new();
    for network in collection_objects(networks, CollectionCall::ScannedNetworks) {
        let Some(bytes) = ns_data(objc_msgSend(network, sel(c"ssidData"))) else {
            continue;
        };
        if valid_ssid_data_len(bytes.len()).is_none() {
            continue;
        }
        if let Some(wanted) = ssid {
            if bytes != wanted {
                continue;
            }
        }
        let rssi = send_isize(network, sel(c"rssiValue"));
        out.push((bytes, rssi));
    }
    Ok(out)
}

pub(super) fn snapshot() -> Result<WifiSnapshot, UnavailableReason> {
    let _pool = Pool::new();
    if !location_authorized(location_authorization_status()) {
        return Err(UnavailableReason::AccessDenied);
    }
    let client = wifi_client()?;
    let interfaces = unsafe { objc_msgSend(client, sel(c"interfaces")) };
    let mut adapters = Vec::new();
    for interface in unsafe { collection_objects(interfaces, CollectionCall::Interfaces) } {
        let name = unsafe { ns_string(objc_msgSend(interface, sel(c"interfaceName"))) };
        let Some(name) = name.filter(|s| !s.is_empty()) else {
            continue;
        };
        let powered = unsafe {
            send_bool(interface, sel(c"powerOn")) && send_bool(interface, sel(c"serviceActive"))
        };
        let mut iface_err = None;
        let (saved, visible) = if powered {
            match unsafe {
                saved_profiles(interface)
                    .and_then(|s| visible_networks(interface, None).map(|v| (s, v)))
            } {
                Ok(pair) => pair,
                Err(reason) => {
                    iface_err = Some(reason);
                    (Vec::new(), Vec::new())
                }
            }
        } else {
            (Vec::new(), Vec::new())
        };
        let networks = intersect_saved_with_visible(&saved, &visible);
        let connected_ssid = if powered && iface_err.is_none() {
            unsafe { ns_string(objc_msgSend(interface, sel(c"ssid"))) }.filter(|s| !s.is_empty())
        } else {
            None
        };
        let state = if !powered {
            AdapterState::Unavailable(UnavailableReason::AdapterDisabled)
        } else if let Some(reason) = iface_err {
            AdapterState::Unavailable(reason)
        } else if connected_ssid.is_some() {
            AdapterState::Connected
        } else {
            AdapterState::Disconnected
        };
        let visible_networks = if powered && iface_err.is_none() {
            visible_network_rows(&saved, &visible, connected_ssid.as_deref())
        } else {
            Vec::new()
        };
        adapters.push(bounded_adapter(AdapterSnapshot {
            id: name.clone(),
            label: name,
            state,
            connected_ssid,
            networks,
            visible_networks,
            scan_restricted: None,
        }));
    }
    if adapters.is_empty() {
        return Ok(WifiSnapshot::failed(UnavailableReason::NoAdapter));
    }
    Ok(WifiSnapshot {
        adapters,
        reason: None,
    })
}

/// Scan and return the actual `CWNetwork *` object whose `ssidData` matches
/// `wanted`. `associateToNetwork:password:error:` expects a `CWNetwork`, not
/// raw SSID bytes, so the scanned object must be passed through unchanged.
unsafe fn find_network_object(interface: Id, wanted: &[u8]) -> Result<Id, UnavailableReason> {
    let filter = data_from_bytes(wanted);
    let (networks, error) = send_scan(
        interface,
        sel(c"scanForNetworksWithSSID:includeHidden:error:"),
        filter,
    );
    let networks = scan_result_or_error(networks, error, |err| unsafe { error_reason(err) })?;
    for network in collection_objects(networks, CollectionCall::ScannedNetworks) {
        let Some(bytes) = ns_data(objc_msgSend(network, sel(c"ssidData"))) else {
            continue;
        };
        if valid_ssid_data_len(bytes.len()) == Some(wanted.len()) && bytes == wanted {
            return Ok(network);
        }
    }
    Err(UnavailableReason::ProfileMissing)
}

/// Reconnect only to a saved network that is currently in range. Passing nil
/// for the password uses the OS keychain and never creates a new profile or
/// changes the preferred-network list. `Accepted` means the request was
/// submitted; the controller waits for a later snapshot before reporting
/// success.
pub(super) fn connect_saved(adapter_id: &str, network_id: &str) -> ActionOutcome {
    let _pool = Pool::new();
    if !location_authorization_status_check() {
        return ActionOutcome::Failed(UnavailableReason::AccessDenied);
    }
    let Ok(interface) = interface_by_name(adapter_id) else {
        return ActionOutcome::Failed(UnavailableReason::NoAdapter);
    };
    let saved = match unsafe { saved_profiles(interface) } {
        Ok(saved) => saved,
        Err(reason) => return ActionOutcome::Failed(reason),
    };
    let Some((_, ssid)) = saved.into_iter().find(|(id, _)| id == network_id) else {
        return ActionOutcome::Failed(UnavailableReason::ProfileMissing);
    };
    // Pass the real CWNetwork object from a fresh scan; building an NSData from
    // raw SSID bytes would be an Objective-C type confusion and crash CoreWLAN.
    let network = match unsafe { find_network_object(interface, &ssid) } {
        Ok(network) => network,
        Err(reason) => return ActionOutcome::Failed(reason),
    };
    let (ok, error) = unsafe {
        send_associate(
            interface,
            sel(c"associateToNetwork:password:error:"),
            network,
        )
    };
    if ok {
        ActionOutcome::Accepted
    } else {
        ActionOutcome::Failed(unsafe { error_reason(error) })
    }
}

fn location_authorization_status_check() -> bool {
    location_authorized(location_authorization_status())
}

pub(super) fn disconnect(adapter_id: &str) -> ActionOutcome {
    let _pool = Pool::new();
    let Ok(interface) = interface_by_name(adapter_id) else {
        return ActionOutcome::Failed(UnavailableReason::NoAdapter);
    };
    // disassociate returns void. Confirmation comes from the next adapter snapshot.
    unsafe {
        send_void(interface, sel(c"disassociate"));
    }
    ActionOutcome::Accepted
}

#[cfg(test)]
mod tests {
    use super::{
        collection_limit, scan_result_or_error, CollectionCall, Id, UnavailableReason,
        MAX_COLLECTION_NETWORKS,
    };
    use std::ptr;

    #[test]
    fn cocoa_scan_error_convention_checks_return_value_before_error() {
        let mut net_sentinel = 0u8;
        let mut err_sentinel = 0u8;
        let non_null_net: Id = ptr::addr_of_mut!(net_sentinel).cast();
        let non_null_err: Id = ptr::addr_of_mut!(err_sentinel).cast();

        // Non-null return succeeds even if `*error` is non-null (indeterminate per Cocoa).
        assert_eq!(
            scan_result_or_error(non_null_net, ptr::null_mut(), |_| {
                panic!("must not read error when return value is non-nil")
            }),
            Ok(non_null_net)
        );
        assert_eq!(
            scan_result_or_error(non_null_net, non_null_err, |_| {
                panic!("must not read error when return value is non-nil")
            }),
            Ok(non_null_net)
        );

        // `(nil, error)` decodes the NSError.
        assert_eq!(
            scan_result_or_error(ptr::null_mut(), non_null_err, |err| {
                assert_eq!(err, non_null_err);
                UnavailableReason::Timeout
            }),
            Err(UnavailableReason::Timeout)
        );

        // `(nil, nil)` fails with InvalidOutput rather than pretending the scan was empty.
        assert_eq!(
            scan_result_or_error(ptr::null_mut(), ptr::null_mut(), |_| {
                panic!("must not decode a null error pointer")
            }),
            Err(UnavailableReason::InvalidOutput)
        );
    }

    #[test]
    fn collection_limits_allow_large_profiles_and_scans_while_bounding_interfaces() {
        assert_eq!(
            collection_limit(CollectionCall::Interfaces),
            crate::wifi::MAX_ADAPTERS
        );
        assert_eq!(
            collection_limit(CollectionCall::SavedProfiles),
            MAX_COLLECTION_NETWORKS
        );
        assert_eq!(
            collection_limit(CollectionCall::ScannedNetworks),
            MAX_COLLECTION_NETWORKS
        );
        assert_eq!(MAX_COLLECTION_NETWORKS, 4096);
    }
}
