//! Linux backend using NetworkManager's `nmcli` with fixed argument vectors.
//!
//! Read path (all read-only):
//! - `nmcli device status` for adapter state and the active connection name.
//! - `nmcli connection show` for saved Wi-Fi profile UUIDs and names.
//! - `nmcli -f 802-11-wireless.ssid connection show <name>` for each profile's
//!   SSID. No password or secret field is ever requested.
//! - `nmcli device wifi list --rescan no ifname <dev>` for in-range SSIDs.
//!
//! A network is emitted only when a saved profile's SSID appears in the scan
//! of that exact interface. `SavedNetwork::id` is the saved profile UUID,
//! never a display name, so a duplicate SSID cannot cause a wrong-profile
//! connection. `connected_ssid` is the real SSID of the active profile,
//! never the profile name.
//!
//! Write path: `nmcli connection up uuid <uuid> ifname <dev>` and
//! `nmcli device disconnect <dev>`. Every argument goes straight to `exec`;
//! no shell interprets a name, and neither passwords nor new profiles are
//! involved.
//!
//! `nmcli --terse` escapes `:` as `\:`, backslash as `\\` and non-ASCII bytes
//! as `\xNN`/`\XNN`; parsing unescapes those sequences before any comparison.

use super::backend::{bounded_adapter, BackendCapabilities, WifiBackend};
use super::cmd::{run, run_until, CommandResult};
use super::model::{
    ActionOutcome, AdapterSnapshot, AdapterState, SavedNetwork, SignalQuality, UnavailableReason,
    WifiSnapshot, MAX_ADAPTERS, MAX_NETWORKS_PER_ADAPTER, MAX_TEXT_CHARS, QUERY_TIMEOUT,
};

const NMCLI: &str = "nmcli";
/// Marker used by nmcli for an absent value.
const NONE: &str = "--";
/// Profile type for Wi-Fi connections in NetworkManager.
const WIFI_TYPE: &str = "802-11-wireless";
const PROFILE_FIELDS: &str = "802-11-wireless.ssid,connection.interface-name";
const BATCH_PROFILE_FIELDS: &str = "connection.uuid,802-11-wireless.ssid,connection.interface-name";
/// Saved profiles asked about in one `nmcli` call, so that its output stays
/// well under the command output limit.
const PROFILE_BATCH: usize = 32;

fn args(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| (*s).to_owned()).collect()
}

/// Reject control characters and cap text from an untrusted tool. Colons and
/// backslashes are retained here: terse escapes are decoded by `unescape`.
fn clean(field: &str) -> String {
    field
        .trim()
        .chars()
        .take(MAX_TEXT_CHARS)
        .filter(|c| !c.is_control())
        .collect()
}

/// Decode NetworkManager terse escaping, including UTF-8 hex byte sequences.
/// Validates every hex escape at a character boundary so slicing a UTF-8
/// string can never panic on malformed output. Both `\xNN` and `\NN` forms are
/// accepted; unknown escapes keep the escaped character.
fn unescape(field: &str) -> String {
    let bytes = field.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            let next = bytes[i + 1];
            if next == b':' || next == b'\\' {
                out.push(next);
                i += 2;
            } else if (next == b'x' || next == b'X') && i + 3 < bytes.len() {
                match parse_hex(field, i + 2) {
                    Some(byte) => {
                        out.push(byte);
                        i += 4;
                    }
                    None => {
                        out.extend_from_slice(&bytes[i..i + 2]);
                        i += 2;
                    }
                }
            } else if next.is_ascii_hexdigit()
                && i + 2 < bytes.len()
                && bytes[i + 2].is_ascii_hexdigit()
            {
                match parse_hex(field, i + 1) {
                    Some(byte) => {
                        out.push(byte);
                        i += 3;
                    }
                    None => {
                        out.push(next);
                        i += 2;
                    }
                }
            } else {
                out.push(next);
                i += 2;
            }
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parse exactly two ASCII hex digits at ASCII byte offsets, which are always
/// character boundaries in a UTF-8 string (all non-ASCII bytes have the high
/// bit set). Returns `None` rather than slicing through a multibyte character.
fn parse_hex(field: &str, start: usize) -> Option<u8> {
    let bytes = field.as_bytes();
    if !bytes.get(start)?.is_ascii_hexdigit() || !bytes.get(start + 1)?.is_ascii_hexdigit() {
        return None;
    }
    let hex = &field[start..start + 2];
    u8::from_str_radix(hex, 16).ok()
}

fn field(field: &str) -> String {
    clean(&unescape(field))
}

/// Split a terse line on unescaped colons. `\:` and `\NN` escapes inside a
/// field must not be treated as separators, otherwise an SSID or profile name
/// containing a colon is silently truncated.
fn split_terse(line: &str) -> Vec<String> {
    split_terse_n(line, usize::MAX)
}

/// Split at most `n` fields on unescaped colons; the final field keeps any
/// remaining unescaped separators. Hex escapes are validated at ASCII byte
/// offsets so slicing cannot panic on malformed UTF-8 output.
fn split_terse_n(line: &str, n: usize) -> Vec<String> {
    if n == 0 {
        return Vec::new();
    }
    let bytes = line.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() && parts.len() + 1 < n {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            let next = bytes[i + 1];
            i += match next {
                b'x' | b'X' if parse_hex(line, i + 2).is_some() => 4,
                c if c.is_ascii_hexdigit()
                    && bytes.get(i + 2).is_some_and(u8::is_ascii_hexdigit) =>
                {
                    3
                }
                _ => 2,
            };
        } else if bytes[i] == b':' {
            parts.push(field(&line[start..i]));
            start = i + 1;
            i += 1;
        } else {
            i += 1;
        }
    }
    parts.push(field(&line[start..]));
    parts
}

/// No leading dash (nmcli option), no leading/trailing whitespace, no control
/// characters and bounded length. Whitespace can otherwise be used to smuggle
/// a leading space into an interface or connection name.
fn safe_id(id: &str) -> bool {
    !id.is_empty()
        && !id.starts_with('-')
        && !id.starts_with(char::is_whitespace)
        && !id.ends_with(char::is_whitespace)
        && id.chars().count() <= MAX_TEXT_CHARS
        && !id.chars().any(char::is_control)
}

/// NetworkManager UUIDs are 8-4-4-4-12 hexadecimal digits. UUIDs come from
/// NetworkManager, never user input; validating the shape keeps `connection up
/// uuid <id>` free of option injection even if tool output is tampered with.
fn valid_uuid(id: &str) -> bool {
    let b = id.as_bytes();
    if b.len() != 36 {
        return false;
    }
    for (i, &c) in b.iter().enumerate() {
        if matches!(i, 8 | 13 | 18 | 23) {
            if c != b'-' {
                return false;
            }
        } else if !c.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

/// One saved Wi-Fi profile: UUID for connecting and name for resolving SSID.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SavedProfile {
    uuid: String,
    name: String,
}

/// One in-range network from `device wifi list`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct VisibleNetwork {
    active: bool,
    ssid: String,
    signal: u32,
}

/// Parse `nmcli --terse connection show` output. Only Wi-Fi profiles with a
/// syntactically valid UUID are kept. No secrets are requested or read.
fn saved_wifi_profiles(text: &str) -> Vec<SavedProfile> {
    let mut out = Vec::new();
    for line in text.lines() {
        let cols = split_terse_n(line, 3);
        if cols.len() < 3 || !matches!(cols[1].as_str(), WIFI_TYPE | "wifi") || cols[2] == NONE {
            continue;
        }
        let uuid = &cols[0];
        if !valid_uuid(uuid) {
            continue;
        }
        out.push(SavedProfile {
            uuid: uuid.clone(),
            name: cols[2].clone(),
        });
    }
    out
}

/// Spaces are significant in a wireless network identity. Never collapse a
/// malformed or overlong name onto a different saved profile.
fn ssid_field(raw: &str) -> Option<String> {
    let name = unescape(raw);
    (!name.is_empty()
        && name != NONE
        && name.len() <= 32
        && !name.contains(char::is_control)
        && !name.contains(char::REPLACEMENT_CHARACTER))
    .then_some(name)
}

/// The first two columns are an active marker and signal percentage. All
/// escaped punctuation, including colons, belongs to the last SSID field.
fn visible_networks(text: &str) -> Vec<VisibleNetwork> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.splitn(3, ':');
            let active = fields.next()? == "*";
            let signal = fields.next()?.trim().parse().unwrap_or(0);
            let ssid = ssid_field(fields.next()?)?;
            Some(VisibleNetwork {
                active,
                ssid,
                signal,
            })
        })
        .collect()
}

struct ProfileSettings {
    ssid: String,
    interface: String,
}
impl ProfileSettings {
    fn for_adapter(&self, device: &str) -> Option<String> {
        (self.interface.is_empty() || self.interface == NONE || self.interface == device)
            .then(|| self.ssid.clone())
    }
}

// `-t -f` on a single connection returns key:value lines. The profile's
// display name can be duplicated, so look up and activate by UUID only.
fn parse_settings(text: &str) -> Option<ProfileSettings> {
    let mut ssid = None;
    let mut interface = None;
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        match key {
            "802-11-wireless.ssid" => ssid = ssid_field(value),
            "connection.interface-name" => interface = Some(field(value)),
            _ => {}
        }
    }
    Some(ProfileSettings {
        ssid: ssid?,
        interface: interface?,
    })
}

fn parse_batched_settings(text: &str) -> std::collections::HashMap<String, ProfileSettings> {
    let mut out = std::collections::HashMap::new();
    let mut current_uuid: Option<String> = None;
    let mut ssid: Option<String> = None;
    let mut interface: Option<String> = None;
    let flush = |out: &mut std::collections::HashMap<String, ProfileSettings>,
                 uuid: &mut Option<String>,
                 ssid: &mut Option<String>,
                 interface: &mut Option<String>| {
        if let (Some(u), Some(s), Some(i)) = (uuid.take(), ssid.take(), interface.take()) {
            if valid_uuid(&u) {
                out.insert(
                    u,
                    ProfileSettings {
                        ssid: s,
                        interface: i,
                    },
                );
            }
        } else {
            *uuid = None;
            *ssid = None;
            *interface = None;
        }
    };
    for line in text.lines() {
        if line.trim().is_empty() {
            flush(&mut out, &mut current_uuid, &mut ssid, &mut interface);
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        match key {
            "connection.uuid" => {
                if current_uuid.is_some() {
                    flush(&mut out, &mut current_uuid, &mut ssid, &mut interface);
                }
                current_uuid = Some(field(value));
            }
            "802-11-wireless.ssid" => ssid = ssid_field(value),
            "connection.interface-name" => interface = Some(field(value)),
            _ => {}
        }
    }
    flush(&mut out, &mut current_uuid, &mut ssid, &mut interface);
    out
}

/// Settings of the saved profiles, asked for in batches. When a batch cannot be
/// read as a whole (an entry is not UTF-8, the output is too large, or a profile
/// was just removed), its profiles are asked for one by one, so that only the
/// bad entry is left out.
fn profile_details(
    uuids: &[&str],
    mut batch: impl FnMut(&[String]) -> Result<CommandResult, UnavailableReason>,
    mut single: impl FnMut(&str) -> Result<Option<ProfileSettings>, UnavailableReason>,
) -> Result<std::collections::HashMap<String, ProfileSettings>, UnavailableReason> {
    let mut details = std::collections::HashMap::new();
    for chunk in uuids.chunks(PROFILE_BATCH) {
        let mut batch_args = args(&[
            "--terse",
            "--fields",
            BATCH_PROFILE_FIELDS,
            "connection",
            "show",
        ]);
        for uuid in chunk {
            batch_args.push("uuid".into());
            batch_args.push((*uuid).to_owned());
        }
        match batch(&batch_args) {
            Ok(result) => {
                details.extend(parse_batched_settings(&result.text));
                if result.success {
                    continue;
                }
                let reason = classify_nmcli_error(
                    result.exit_code,
                    &result.stderr,
                    UnavailableReason::ProfileMissing,
                );
                if !matches!(
                    reason,
                    UnavailableReason::ProfileMissing | UnavailableReason::InvalidOutput
                ) {
                    return Err(reason);
                }
            }
            Err(UnavailableReason::InvalidOutput) => {}
            Err(reason) => return Err(reason),
        }
        for uuid in chunk {
            if details.contains_key(*uuid) {
                continue;
            }
            match single(uuid) {
                Ok(Some(setting)) => {
                    details.insert((*uuid).to_owned(), setting);
                }
                Ok(None) | Err(UnavailableReason::InvalidOutput) => {}
                Err(reason) => return Err(reason),
            }
        }
    }
    Ok(details)
}

fn parse_wifi_device_rows(text: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    for line in text.lines() {
        let cols = split_terse(line);
        if cols.len() < 4 || cols[1] != "wifi" || cols[0].is_empty() || !safe_id(&cols[0]) {
            continue;
        }
        out.push(cols);
        if out.len() >= MAX_ADAPTERS {
            break;
        }
    }
    out
}

/// Classify a non-zero `nmcli` exit status and bounded stderr text into a
/// stable reason code. Never returns raw stderr text.
fn classify_nmcli_error(
    exit_code: Option<i32>,
    stderr: &str,
    default: UnavailableReason,
) -> UnavailableReason {
    let lower = stderr.to_ascii_lowercase();
    if exit_code == Some(8)
        || lower.contains("networkmanager is not running")
        || lower.contains("could not create nmclient")
        || lower.contains("nm is not running")
    {
        return UnavailableReason::ServiceNotActive;
    }
    if lower.contains("not authorized")
        || lower.contains("insufficient privileges")
        || lower.contains("permission denied")
        || lower.contains("polkit")
        || lower.contains("not allowed")
    {
        return UnavailableReason::PermissionDenied;
    }
    if lower.contains("wi-fi is disabled")
        || lower.contains("wifi is disabled")
        || lower.contains("radio is disabled")
        || lower.contains("rfkill")
    {
        return UnavailableReason::AdapterDisabled;
    }
    if exit_code == Some(127) {
        return UnavailableReason::ToolMissing;
    }
    default
}

fn settings(
    uuid: &str,
    deadline: std::time::Instant,
) -> Result<Option<ProfileSettings>, UnavailableReason> {
    let result = run_until(
        NMCLI,
        &args(&[
            "--terse",
            "--fields",
            PROFILE_FIELDS,
            "connection",
            "show",
            "uuid",
            uuid,
        ]),
        deadline,
    )?;
    if !result.success {
        let classified = classify_nmcli_error(
            result.exit_code,
            &result.stderr,
            UnavailableReason::ProfileMissing,
        );
        return match classified {
            UnavailableReason::ServiceNotActive
            | UnavailableReason::PermissionDenied
            | UnavailableReason::ToolMissing => Err(classified),
            _ => Ok(None),
        };
    }
    parse_settings(&result.text)
        .map(Some)
        .ok_or(UnavailableReason::InvalidOutput)
}

/// The STATE column of `nmcli device status`. The step a connection attempt is
/// at, and that something else brought the device up, follow in parentheses:
/// `connecting (getting IP configuration)`, `connected (externally)`.
fn device_state(text: &str) -> AdapterState {
    match text.split(" (").next().unwrap_or(text) {
        "connected" => AdapterState::Connected,
        "connecting" => AdapterState::Connecting,
        "disconnected" => AdapterState::Disconnected,
        _ => AdapterState::Unavailable(UnavailableReason::AdapterNotReady),
    }
}

/// Build one adapter from the bounded command outputs. Saved Wi-Fi profiles
/// matching a visible SSID are emitted first with `visible: true`; remaining
/// out-of-range saved profiles for this adapter are appended with
/// `visible: false` (matching Windows), bounded by `MAX_NETWORKS_PER_ADAPTER`.
/// Only UUIDs from a fresh saved-profile query are resolved.
fn adapter_from_outputs(
    cols: &[String],
    wifi: &str,
    saved: &[SavedProfile],
    profile_ssid: &dyn Fn(&str) -> Option<String>,
    scan_restricted: Option<UnavailableReason>,
) -> AdapterSnapshot {
    let device = cols[0].clone();
    let state = device_state(&cols[2]);
    let visible = visible_networks(wifi);
    let mut networks = Vec::new();
    let mut out_of_range = Vec::new();
    for profile in saved {
        let Some(ssid) = profile_ssid(&profile.uuid) else {
            continue;
        };
        if let Some(network) = visible
            .iter()
            .filter(|n| n.ssid == ssid)
            .max_by_key(|n| n.signal)
        {
            if networks.len() < MAX_NETWORKS_PER_ADAPTER {
                networks.push(SavedNetwork {
                    id: profile.uuid.clone(),
                    ssid,
                    signal: SignalQuality::new(network.signal),
                    visible: true,
                });
            }
        } else if out_of_range.len() < MAX_NETWORKS_PER_ADAPTER {
            out_of_range.push(SavedNetwork {
                id: profile.uuid.clone(),
                ssid,
                signal: SignalQuality::new(0),
                visible: false,
            });
        }
    }
    for net in out_of_range {
        if networks.len() >= MAX_NETWORKS_PER_ADAPTER {
            break;
        }
        networks.push(net);
    }
    // Profile names can be duplicated. Prefer the actual active access point
    // and fall back to a profile only if its display name is unambiguous.
    // When scanning is restricted (`scan_restricted.is_some()`), no scan table
    // exists to cross-check against, so an unambiguous active profile name in
    // `cols[3]` resolves `connected_ssid` directly.
    let connected_ssid = if state == AdapterState::Connected {
        visible
            .iter()
            .find(|row| row.active)
            .map(|row| row.ssid.clone())
            .or_else(|| {
                let name = cols
                    .get(3)
                    .filter(|name| !name.is_empty() && *name != NONE)?;
                let mut matches = saved.iter().filter(|profile| profile.name == *name);
                let selected = matches.next()?;
                if matches.next().is_some() {
                    return None;
                }
                profile_ssid(&selected.uuid).filter(|ssid| {
                    scan_restricted.is_some() || visible.iter().any(|row| row.ssid == *ssid)
                })
            })
    } else {
        None
    };
    // Read-only view of everything in the cached scan, including networks with
    // no saved profile. Unsaved rows have no UUID and cannot be reconnected.
    let saved_ssids: Vec<String> = saved
        .iter()
        .filter_map(|profile| profile_ssid(&profile.uuid))
        .collect();
    let visible_networks =
        super::visible::merge_visible_networks(visible.iter().map(|row| super::VisibleNetwork {
            ssid: row.ssid.clone(),
            signal: SignalQuality::new(row.signal),
            saved: saved_ssids.contains(&row.ssid),
            // Same rule as Windows and macOS: the adapter's resolved SSID, not
            // every row that carries an in-use marker.
            connected: connected_ssid.as_deref() == Some(row.ssid.as_str()),
        }));
    AdapterSnapshot {
        id: device.clone(),
        label: device,
        state,
        connected_ssid,
        networks,
        visible_networks,
        scan_restricted,
    }
}

fn snapshot_inner() -> Result<WifiSnapshot, UnavailableReason> {
    // One shared deadline across every command: a single poll never blocks its
    // worker for more than QUERY_TIMEOUT in total.
    let deadline = std::time::Instant::now() + QUERY_TIMEOUT;
    let devices = run_until(
        NMCLI,
        &args(&[
            "--terse",
            "--fields",
            "DEVICE,TYPE,STATE,CONNECTION",
            "device",
            "status",
        ]),
        deadline,
    )?;
    if !devices.success {
        return Err(classify_nmcli_error(
            devices.exit_code,
            &devices.stderr,
            UnavailableReason::InvalidOutput,
        ));
    }
    let wifi_devices = parse_wifi_device_rows(&devices.text);
    if wifi_devices.is_empty() {
        return Ok(WifiSnapshot::failed(UnavailableReason::NoAdapter));
    }
    let profiles = run_until(
        NMCLI,
        &args(&[
            "--terse",
            "--fields",
            "UUID,TYPE,NAME",
            "connection",
            "show",
        ]),
        deadline,
    )?;
    if !profiles.success {
        return Err(classify_nmcli_error(
            profiles.exit_code,
            &profiles.stderr,
            UnavailableReason::InvalidOutput,
        ));
    }
    let saved = saved_wifi_profiles(&profiles.text);
    let uuids: Vec<&str> = saved
        .iter()
        .take(MAX_NETWORKS_PER_ADAPTER * 2)
        .map(|profile| profile.uuid.as_str())
        .collect();
    let details = profile_details(
        &uuids,
        |batch_args| run_until(NMCLI, batch_args, deadline),
        |uuid| settings(uuid, deadline),
    )?;
    let mut adapters = Vec::new();
    for cols in wifi_devices {
        let device = cols[0].clone();
        // One bounded scan per adapter; the output is filtered by ifname so a
        // multi-NIC device never mixes scan results between interfaces.
        let scan = run_until(
            NMCLI,
            &args(&[
                "--terse",
                "--fields",
                "IN-USE,SIGNAL,SSID",
                "device",
                "wifi",
                "list",
                "--rescan",
                "no",
                "ifname",
                &device,
            ]),
            deadline,
        );
        let scan = scan?;
        if !scan.success {
            let reason = classify_nmcli_error(
                scan.exit_code,
                &scan.stderr,
                UnavailableReason::AdapterNotReady,
            );
            let resolver = |uuid: &str| details.get(uuid)?.for_adapter(&device);
            let state = device_state(&cols[2]);
            if matches!(
                reason,
                UnavailableReason::PermissionDenied | UnavailableReason::AccessDenied
            ) && !matches!(state, AdapterState::Unavailable(_))
            {
                let adapter = adapter_from_outputs(&cols, "", &saved, &resolver, Some(reason));
                adapters.push(bounded_adapter(adapter));
            } else {
                adapters.push(AdapterSnapshot {
                    id: device.clone(),
                    label: device,
                    state: AdapterState::Unavailable(reason),
                    connected_ssid: None,
                    networks: Vec::new(),
                    visible_networks: Vec::new(),
                    scan_restricted: Some(reason),
                });
            }
            continue;
        }
        let wifi_text = scan.text;
        let resolver = |uuid: &str| details.get(uuid)?.for_adapter(&device);
        adapters.push(bounded_adapter(adapter_from_outputs(
            &cols, &wifi_text, &saved, &resolver, None,
        )));
    }
    if adapters.is_empty() {
        return Ok(WifiSnapshot::failed(UnavailableReason::NoAdapter));
    }
    Ok(WifiSnapshot {
        adapters,
        reason: None,
    })
}

/// Pure parser over command outputs used by `snapshot`. Only visible networks
/// that match a saved profile are emitted. The SSID resolver is supplied by
/// the test so no subprocess runs and profile names may differ from SSIDs.
#[cfg(test)]
fn snapshot_from_outputs_with_ssids(
    devices: &str,
    profiles: &str,
    scans: &[&str],
    ssids: &[(&str, &str)],
) -> Result<WifiSnapshot, UnavailableReason> {
    let saved = saved_wifi_profiles(profiles);
    let resolve = |uuid: &str| {
        let name = &saved.iter().find(|p| p.uuid == uuid)?.name;
        ssids
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, ssid)| (*ssid).to_owned())
    };
    let mut adapters = Vec::new();
    for (idx, line) in devices.lines().enumerate() {
        let cols = split_terse(line);
        if cols.len() < 4 || cols[1] != "wifi" || cols[0].is_empty() {
            continue;
        }
        let scan = scans.get(idx).copied().unwrap_or("");
        adapters.push(bounded_adapter(adapter_from_outputs(
            &cols, scan, &saved, &resolve, None,
        )));
    }
    if adapters.is_empty() {
        return Ok(WifiSnapshot::failed(UnavailableReason::NoAdapter));
    }
    Ok(WifiSnapshot {
        adapters,
        reason: None,
    })
}

#[cfg(test)]
fn snapshot_from_outputs(
    devices: &str,
    profiles: &str,
    scans: &[&str],
) -> Result<WifiSnapshot, UnavailableReason> {
    let parsed = saved_wifi_profiles(profiles);
    let pairs: Vec<(&str, &str)> = parsed
        .iter()
        .map(|p| (p.name.as_str(), p.name.as_str()))
        .collect();
    snapshot_from_outputs_with_ssids(devices, profiles, scans, &pairs)
}

/// Validate a connect request against a fresh, adapter-scoped snapshot before
/// activating a connection. Both the saved profile UUID and its SSID must be
/// present in this adapter's scan when scanning is permitted; when scanning is
/// blocked by `PermissionDenied`/`AccessDenied`, degrade to validating the saved
/// Wi-Fi profile UUID and interface binding before activating (matching Windows).
fn connect_saved_with(
    adapter_id: &str,
    network_id: &str,
    mut scan_wifi: impl FnMut() -> Result<CommandResult, UnavailableReason>,
    mut list_profiles: impl FnMut() -> Result<CommandResult, UnavailableReason>,
    mut read_settings: impl FnMut(&str) -> Result<Option<ProfileSettings>, UnavailableReason>,
    mut activate: impl FnMut(&str, &str) -> Result<CommandResult, UnavailableReason>,
) -> ActionOutcome {
    if !safe_id(adapter_id) || !valid_uuid(network_id) {
        return ActionOutcome::Failed(UnavailableReason::ProfileMissing);
    }
    let visible = match scan_wifi() {
        Ok(result) if result.success => Some(visible_networks(&result.text)),
        Ok(result) => {
            let reason = classify_nmcli_error(
                result.exit_code,
                &result.stderr,
                UnavailableReason::InvalidOutput,
            );
            if matches!(
                reason,
                UnavailableReason::PermissionDenied | UnavailableReason::AccessDenied
            ) {
                None
            } else {
                return ActionOutcome::Failed(reason);
            }
        }
        Err(UnavailableReason::PermissionDenied | UnavailableReason::AccessDenied) => None,
        Err(reason) => return ActionOutcome::Failed(reason),
    };
    // A profile with this exact UUID must still exist and be a Wi-Fi profile.
    let profile_result = match list_profiles() {
        Ok(result) => result,
        Err(reason) => return ActionOutcome::Failed(reason),
    };
    if !profile_result.success {
        return ActionOutcome::Failed(classify_nmcli_error(
            profile_result.exit_code,
            &profile_result.stderr,
            UnavailableReason::ProfileMissing,
        ));
    }
    let Some(target) = saved_wifi_profiles(&profile_result.text)
        .into_iter()
        .find(|p| p.uuid == network_id)
    else {
        return ActionOutcome::Failed(UnavailableReason::ProfileMissing);
    };
    let ssid = match read_settings(&target.uuid) {
        Ok(Some(profile)) => profile.for_adapter(adapter_id),
        Ok(None) => None,
        Err(reason) => return ActionOutcome::Failed(reason),
    };
    let Some(ssid) = ssid else {
        return ActionOutcome::Failed(UnavailableReason::ProfileMissing);
    };
    if let Some(visible) = visible {
        if !visible.iter().any(|n| n.ssid == ssid) {
            return ActionOutcome::Failed(UnavailableReason::ProfileMissing);
        }
    }
    match activate(network_id, adapter_id) {
        Ok(result) if result.success => ActionOutcome::Accepted,
        Ok(result) => ActionOutcome::Failed(classify_nmcli_error(
            result.exit_code,
            &result.stderr,
            UnavailableReason::ConnectFailed,
        )),
        Err(reason) => ActionOutcome::Failed(reason),
    }
}

fn connect_saved(adapter_id: &str, network_id: &str) -> ActionOutcome {
    let deadline = std::time::Instant::now() + QUERY_TIMEOUT;
    connect_saved_with(
        adapter_id,
        network_id,
        || {
            run_until(
                NMCLI,
                &args(&[
                    "--terse",
                    "--fields",
                    "IN-USE,SIGNAL,SSID",
                    "device",
                    "wifi",
                    "list",
                    "--rescan",
                    "no",
                    "ifname",
                    adapter_id,
                ]),
                deadline,
            )
        },
        || {
            run_until(
                NMCLI,
                &args(&[
                    "--terse",
                    "--fields",
                    "UUID,TYPE,NAME",
                    "connection",
                    "show",
                ]),
                deadline,
            )
        },
        |uuid| settings(uuid, deadline),
        |uuid, dev| {
            run_until(
                NMCLI,
                &args(&["connection", "up", "uuid", uuid, "ifname", dev]),
                deadline,
            )
        },
    )
}

fn is_known_wifi_device(device_status: &str, adapter_id: &str) -> bool {
    parse_wifi_device_rows(device_status)
        .iter()
        .any(|cols| cols[0] == adapter_id)
}

fn disconnect_with(
    adapter_id: &str,
    mut query_status: impl FnMut() -> Result<CommandResult, UnavailableReason>,
    mut run_disconnect: impl FnMut(&str) -> Result<CommandResult, UnavailableReason>,
) -> ActionOutcome {
    if !safe_id(adapter_id) {
        return ActionOutcome::Failed(UnavailableReason::NoAdapter);
    }
    let devices = match query_status() {
        Ok(result) => result,
        Err(reason) => return ActionOutcome::Failed(reason),
    };
    if !devices.success {
        return ActionOutcome::Failed(classify_nmcli_error(
            devices.exit_code,
            &devices.stderr,
            UnavailableReason::InvalidOutput,
        ));
    }
    if !is_known_wifi_device(&devices.text, adapter_id) {
        return ActionOutcome::Failed(UnavailableReason::NoAdapter);
    }
    match run_disconnect(adapter_id) {
        Ok(result) if result.success => ActionOutcome::Accepted,
        Ok(result) => ActionOutcome::Failed(classify_nmcli_error(
            result.exit_code,
            &result.stderr,
            UnavailableReason::ConnectFailed,
        )),
        Err(reason) => ActionOutcome::Failed(reason),
    }
}

fn disconnect(adapter_id: &str) -> ActionOutcome {
    let deadline = std::time::Instant::now() + QUERY_TIMEOUT;
    disconnect_with(
        adapter_id,
        || {
            run(
                NMCLI,
                &args(&[
                    "--terse",
                    "--fields",
                    "DEVICE,TYPE,STATE,CONNECTION",
                    "device",
                    "status",
                ]),
            )
        },
        |dev| run_until(NMCLI, &args(&["device", "disconnect", dev]), deadline),
    )
}

pub(crate) struct LinuxNmcliBackend;

impl WifiBackend for LinuxNmcliBackend {
    fn capabilities(&self) -> BackendCapabilities {
        BackendCapabilities {
            list: true,
            connect_saved: true,
            disconnect: true,
            backend: "linux-nmcli",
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
    use super::{
        field, safe_id, saved_wifi_profiles, snapshot_from_outputs,
        snapshot_from_outputs_with_ssids, split_terse_n, unescape, valid_uuid, visible_networks,
        ActionOutcome, AdapterState, SignalQuality, UnavailableReason,
    };

    const UUID_A: &str = "11111111-2222-3333-4444-555555555555";
    const UUID_B: &str = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";

    #[test]
    fn decodes_terse_escapes_before_cleaning() {
        assert_eq!(unescape("cafe\\:24"), "cafe:24");
        assert_eq!(unescape("Cafe\\\\Bar"), "Cafe\\Bar");
        assert_eq!(unescape("a\\3Ab\\2Ec"), "a:b.c");
        assert_eq!(unescape("a\\x3Ab\\x2Ec"), "a:b.c");
        assert_eq!(field("a\\3Ab\n"), "a:b");
    }

    #[test]
    fn malformed_utf8_escapes_never_panic() {
        // A non-ASCII character before a broken escape: slicing at raw byte
        // offsets used to panic here. Both forms must degrade gracefully.
        let input = "☕\\xZZ\\Qtail";
        let _ = unescape(input);
        let _ = split_terse_n(input, 3);
        assert_eq!(unescape("é\\3A"), "é:");
    }

    #[test]
    fn escaped_colons_are_not_field_separators() {
        let cols = split_terse_n("*:90:Home\\:5G", 3);
        assert_eq!(cols, vec!["*", "90", "Home:5G"]);
    }

    #[test]
    fn validates_profile_uuids() {
        assert!(valid_uuid(UUID_A));
        assert!(!valid_uuid("not-a-uuid"));
        assert!(!valid_uuid("11111111-2222-3333-4444-55555555555g"));
    }

    #[test]
    fn device_states_are_read_with_their_detail_in_parentheses() {
        use super::device_state;
        for (text, state) in [
            ("connected", AdapterState::Connected),
            ("connected (externally)", AdapterState::Connected),
            ("connecting (prepare)", AdapterState::Connecting),
            ("connecting (need authentication)", AdapterState::Connecting),
            (
                "connecting (getting IP configuration)",
                AdapterState::Connecting,
            ),
            ("disconnected", AdapterState::Disconnected),
        ] {
            assert_eq!(device_state(text), state, "{text}");
        }
        for text in ["unavailable", "unmanaged", "connection failed", ""] {
            assert!(matches!(device_state(text), AdapterState::Unavailable(_)));
        }
    }

    #[test]
    fn parses_saved_profiles_and_visible_networks() {
        let profiles =
            format!("{UUID_A}:802-11-wireless:Home\\:5G\n{UUID_B}:802-11-ethernet:Wired\n");
        let saved = saved_wifi_profiles(&profiles);
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].uuid, UUID_A);
        assert_eq!(saved[0].name, "Home:5G");

        let visible = visible_networks("*:90:Home\\:5G\n*:50:Guest\n*:30:--\n");
        assert_eq!(visible.len(), 2);
        assert_eq!(visible[0].ssid, "Home:5G");
        assert_eq!(visible[0].signal, 90);
    }

    #[test]
    fn snapshot_intersects_saved_profiles_with_scanned_ssids() {
        // In this fixture the profile name differs from the SSID; the test
        // resolver below maps it to the real SSID, mirroring `connection show`.
        let devices = "wlan0:wifi:connected:Home-Profile\neth0:ethernet:connected:Wired\n";
        let profiles =
            format!("{UUID_A}:802-11-wireless:Home-Profile\n{UUID_B}:802-11-wireless:Office\n");
        let scan = "*:90:Home\\:5G\n*:50:Stranger\n";
        let snap = snapshot_from_outputs_with_ssids(
            devices,
            &profiles,
            &[scan],
            &[("Home-Profile", "Home:5G"), ("Office", "Office")],
        )
        .unwrap();
        assert_eq!(snap.adapters.len(), 1);
        assert_eq!(snap.adapters[0].state, AdapterState::Connected);
        assert_eq!(snap.adapters[0].id, "wlan0");
        // Stranger is visible but has no saved profile and is excluded from
        // saved networks. Out-of-range saved profile "Office" is included as
        // visible: false (matching Windows).
        assert_eq!(snap.adapters[0].networks.len(), 2);
        let net = &snap.adapters[0].networks[0];
        assert_eq!(net.id, UUID_A);
        assert_eq!(net.ssid, "Home:5G");
        assert_eq!(net.signal, SignalQuality::new(90));
        assert!(net.visible);
        let office = &snap.adapters[0].networks[1];
        assert_eq!(office.id, UUID_B);
        assert_eq!(office.ssid, "Office");
        assert_eq!(office.signal, SignalQuality::new(0));
        assert!(!office.visible);
        // Visible list includes the unsaved "Stranger" scan row as read-only.
        assert_eq!(snap.adapters[0].visible_networks.len(), 2);
        let home = snap.adapters[0]
            .visible_networks
            .iter()
            .find(|v| v.ssid == "Home:5G")
            .unwrap();
        assert!(home.saved && home.connected);
        let stranger = snap.adapters[0]
            .visible_networks
            .iter()
            .find(|v| v.ssid == "Stranger")
            .unwrap();
        assert!(!stranger.saved && !stranger.connected);
        // connected_ssid is the resolved SSID, not the profile name.
        assert_eq!(snap.adapters[0].connected_ssid.as_deref(), Some("Home:5G"));
    }

    #[test]
    fn active_scan_row_beats_a_duplicate_profile_name_and_keeps_ssid_spaces() {
        let profiles = format!("{UUID_A}:wifi:Same\n{UUID_B}:wifi:Same\n");
        let saved = saved_wifi_profiles(&profiles);
        let row = super::adapter_from_outputs(
            &super::split_terse("wlan0:wifi:connected:Same"),
            ":30:Home\n*:65: Home \n:90:Home\n",
            &saved,
            &|uuid| Some(if uuid == UUID_A { "Home" } else { " Home " }.to_owned()),
            None,
        );
        assert_eq!(row.connected_ssid.as_deref(), Some(" Home "));
        assert_eq!(row.networks[0].signal, SignalQuality::new(90));
        assert_eq!(row.networks[1].signal, SignalQuality::new(65));
        let setting =
            super::parse_settings("802-11-wireless.ssid: Home \nconnection.interface-name:\n")
                .unwrap();
        assert_eq!(setting.ssid, " Home ");
    }

    #[test]
    fn duplicate_ssid_profiles_stay_distinct_by_uuid() {
        let devices = "wlan0:wifi:disconnected:--\n";
        let profiles =
            format!("{UUID_A}:802-11-wireless:SameName\n{UUID_B}:802-11-wireless:SameName\n");
        let snap = snapshot_from_outputs(devices, &profiles, &["*:60:SameName\n"]).unwrap();
        let ids: Vec<_> = snap.adapters[0]
            .networks
            .iter()
            .map(|n| n.id.as_str())
            .collect();
        assert_eq!(ids, vec![UUID_A, UUID_B]);
    }

    #[test]
    fn terse_profile_values_are_decoded_and_restricted_to_the_selected_interface() {
        let profile = super::parse_settings(
            "802-11-wireless.ssid:Test\\:5G\nconnection.interface-name:wlan1\n",
        )
        .unwrap();
        assert_eq!(profile.for_adapter("wlan1").as_deref(), Some("Test:5G"));
        assert_eq!(profile.for_adapter("wlan0"), None);
        assert!(super::parse_settings("802-11-wireless.ssid:NO_INTERFACE_FIELD").is_none());
        assert_eq!(saved_wifi_profiles(&format!("{UUID_A}:wifi:Work")).len(), 1);
    }

    #[test]
    fn rejects_option_injection() {
        assert!(safe_id("wlan0"));
        assert!(!safe_id("--delete"));
        assert!(!safe_id(" bad"));
        assert!(!safe_id("a\nb"));
    }

    #[test]
    fn connect_rejects_non_uuid_network_id() {
        assert_eq!(
            super::connect_saved("wlan0", "--delete"),
            ActionOutcome::Failed(UnavailableReason::ProfileMissing)
        );
    }

    #[test]
    fn classifies_nmcli_stderr_and_exit_codes() {
        use super::classify_nmcli_error;
        assert_eq!(
            classify_nmcli_error(
                Some(8),
                "Error: NetworkManager is not running.",
                UnavailableReason::InvalidOutput,
            ),
            UnavailableReason::ServiceNotActive
        );
        assert_eq!(
            classify_nmcli_error(
                Some(1),
                "Error: Could not create NMClient object: Failed to connect",
                UnavailableReason::InvalidOutput,
            ),
            UnavailableReason::ServiceNotActive
        );
        assert_eq!(
            classify_nmcli_error(
                Some(4),
                "Error: Insufficient privileges.",
                UnavailableReason::ConnectFailed,
            ),
            UnavailableReason::PermissionDenied
        );
        assert_eq!(
            classify_nmcli_error(
                Some(1),
                "Error: Not authorized to control networking (polkit).",
                UnavailableReason::InvalidOutput,
            ),
            UnavailableReason::PermissionDenied
        );
        assert_eq!(
            classify_nmcli_error(
                Some(10),
                "Error: Wi-Fi is disabled.",
                UnavailableReason::AdapterNotReady,
            ),
            UnavailableReason::AdapterDisabled
        );
        assert_eq!(
            classify_nmcli_error(
                Some(127),
                "nmcli: not found",
                UnavailableReason::InvalidOutput
            ),
            UnavailableReason::ToolMissing
        );
        assert_eq!(
            classify_nmcli_error(
                Some(10),
                "Error: unknown connection",
                UnavailableReason::ProfileMissing
            ),
            UnavailableReason::ProfileMissing
        );
    }

    #[test]
    fn merges_visible_profiles_before_out_of_range_profiles() {
        let devices = "wlan0:wifi:disconnected:--\n";
        let profiles = format!("{UUID_A}:802-11-wireless:Away\n{UUID_B}:802-11-wireless:Here\n");
        let snap = snapshot_from_outputs(devices, &profiles, &["*:75:Here\n"]).unwrap();
        let nets = &snap.adapters[0].networks;
        assert_eq!(nets.len(), 2);
        assert_eq!(nets[0].ssid, "Here");
        assert!(nets[0].visible);
        assert_eq!(nets[0].signal, SignalQuality::new(75));
        assert_eq!(nets[1].ssid, "Away");
        assert!(!nets[1].visible);
        assert_eq!(nets[1].signal, SignalQuality::new(0));
    }

    #[test]
    fn batched_settings_and_wifi_device_precheck_avoid_unnecessary_queries() {
        assert!(super::parse_wifi_device_rows(
            "eth0:ethernet:connected:Wired\nlo:loopback:unmanaged:--\n"
        )
        .is_empty());
        assert_eq!(
            super::parse_wifi_device_rows("eth0:ethernet:connected:Wired\nwlan0:wifi:connected:Home\n--bad:wifi:disconnected:--\n").len(),
            1
        );
        let raw = format!(
            "connection.uuid:{UUID_A}\n802-11-wireless.ssid:Home\\:5G\nconnection.interface-name:wlan0\n\n\
             connection.uuid:{UUID_B}\n802-11-wireless.ssid:Office\nconnection.interface-name:--\n"
        );
        let parsed = super::parse_batched_settings(&raw);
        assert_eq!(parsed.len(), 2);
        assert_eq!(
            parsed[UUID_A].for_adapter("wlan0").as_deref(),
            Some("Home:5G")
        );
        assert_eq!(parsed[UUID_A].for_adapter("wlan1"), None);
        assert_eq!(
            parsed[UUID_B].for_adapter("wlan1").as_deref(),
            Some("Office")
        );
    }

    #[test]
    fn an_unreadable_batch_only_loses_the_bad_profile() {
        let uuids: Vec<String> = (0..super::PROFILE_BATCH + 3)
            .map(|n| format!("{n:08x}-2222-3333-4444-555555555555"))
            .collect();
        let ids: Vec<&str> = uuids.iter().map(String::as_str).collect();
        let bad = ids[1];
        let block = |uuid: &str| {
            format!(
                "connection.uuid:{uuid}\n802-11-wireless.ssid:Home\nconnection.interface-name:\n"
            )
        };
        let mut sizes = Vec::new();
        let details = super::profile_details(
            &ids,
            |args| {
                let asked: Vec<&str> = args
                    .iter()
                    .skip_while(|a| *a != "uuid")
                    .filter(|a| *a != "uuid")
                    .map(String::as_str)
                    .collect();
                sizes.push(asked.len());
                if asked.contains(&bad) {
                    return Err(UnavailableReason::InvalidOutput);
                }
                Ok(super::CommandResult {
                    success: true,
                    exit_code: Some(0),
                    text: asked.iter().map(|uuid| block(uuid)).collect(),
                    stderr: String::new(),
                })
            },
            |uuid| {
                if uuid == bad {
                    return Err(UnavailableReason::InvalidOutput);
                }
                Ok(super::parse_settings(&block(uuid)))
            },
        )
        .unwrap();
        assert_eq!(sizes, [super::PROFILE_BATCH, 3]);
        assert_eq!(details.len(), ids.len() - 1);
        assert!(!details.contains_key(bad));
    }

    #[test]
    fn disconnect_rejects_non_wifi_devices_and_help_argument() {
        let status = "eth0:ethernet:connected:Wired\n\
                      wg0:wireguard:connected:wg0\n\
                      tun0:tun:connected:tun0\n\
                      wlan0:wifi:connected:Home\n";
        let ok = |text: &str| {
            Ok(super::CommandResult {
                success: true,
                exit_code: Some(0),
                text: text.to_owned(),
                stderr: String::new(),
            })
        };
        for forbidden in ["eth0", "wg0", "tun0", "help", "--help", "missing"] {
            let mut called = false;
            let outcome = super::disconnect_with(
                forbidden,
                || ok(status),
                |_| {
                    called = true;
                    ok("")
                },
            );
            assert_eq!(
                outcome,
                ActionOutcome::Failed(UnavailableReason::NoAdapter),
                "{forbidden}"
            );
            assert!(!called, "disconnect must not run for {forbidden}");
        }
        let mut disconnected = None;
        let outcome = super::disconnect_with(
            "wlan0",
            || ok(status),
            |dev| {
                disconnected = Some(dev.to_owned());
                ok("")
            },
        );
        assert_eq!(outcome, ActionOutcome::Accepted);
        assert_eq!(disconnected.as_deref(), Some("wlan0"));
    }

    #[test]
    fn connect_saved_degrades_when_scan_is_permission_denied_but_checks_profile_and_adapter() {
        let profiles = format!("{UUID_A}:802-11-wireless:Home\n{UUID_B}:802-11-wireless:Office\n");
        let ok = |text: &str| {
            Ok(super::CommandResult {
                success: true,
                exit_code: Some(0),
                text: text.to_owned(),
                stderr: String::new(),
            })
        };
        let polkit_denied = || {
            Ok(super::CommandResult {
                success: false,
                exit_code: Some(4),
                text: String::new(),
                stderr: "Error: Not authorized to scan Wi-Fi (polkit).".to_owned(),
            })
        };

        // PermissionDenied from nmcli stderr degrades to profile + adapter check and connects.
        let mut activated = None;
        let outcome = super::connect_saved_with(
            "wlan0",
            UUID_A,
            polkit_denied,
            || ok(&profiles),
            |uuid| {
                assert_eq!(uuid, UUID_A);
                Ok(super::parse_settings(
                    "802-11-wireless.ssid:Home-5G\nconnection.interface-name:wlan0\n",
                ))
            },
            |uuid, dev| {
                activated = Some((uuid.to_owned(), dev.to_owned()));
                ok("")
            },
        );
        assert_eq!(outcome, ActionOutcome::Accepted);
        assert_eq!(activated, Some((UUID_A.to_owned(), "wlan0".to_owned())));

        // AccessDenied from command execution also degrades cleanly.
        let outcome = super::connect_saved_with(
            "wlan0",
            UUID_A,
            || Err(UnavailableReason::AccessDenied),
            || ok(&profiles),
            |_| {
                Ok(super::parse_settings(
                    "802-11-wireless.ssid:Home-5G\nconnection.interface-name:--\n",
                ))
            },
            |_, _| ok(""),
        );
        assert_eq!(outcome, ActionOutcome::Accepted);

        // Profile bound to a different interface is still rejected under degraded scan.
        let mut wrong_iface_activated = false;
        let outcome = super::connect_saved_with(
            "wlan0",
            UUID_B,
            polkit_denied,
            || ok(&profiles),
            |_| {
                Ok(super::parse_settings(
                    "802-11-wireless.ssid:Office\nconnection.interface-name:wlan1\n",
                ))
            },
            |_, _| {
                wrong_iface_activated = true;
                ok("")
            },
        );
        assert_eq!(
            outcome,
            ActionOutcome::Failed(UnavailableReason::ProfileMissing)
        );
        assert!(!wrong_iface_activated);

        // Non-permission scan errors (e.g. NetworkManager stopped) do not degrade.
        let mut stopped_activated = false;
        let outcome = super::connect_saved_with(
            "wlan0",
            UUID_A,
            || {
                Ok(super::CommandResult {
                    success: false,
                    exit_code: Some(8),
                    text: String::new(),
                    stderr: "Error: NetworkManager is not running.".to_owned(),
                })
            },
            || ok(&profiles),
            |_| Ok(None),
            |_, _| {
                stopped_activated = true;
                ok("")
            },
        );
        assert_eq!(
            outcome,
            ActionOutcome::Failed(UnavailableReason::ServiceNotActive)
        );
        assert!(!stopped_activated);
    }

    #[test]
    fn adapter_resolves_unambiguous_connected_ssid_under_scan_restricted() {
        let profiles =
            format!("{UUID_A}:802-11-wireless:Home-Profile\n{UUID_B}:802-11-wireless:Office\n");
        let saved = saved_wifi_profiles(&profiles);
        let resolver = |uuid: &str| {
            if uuid == UUID_A {
                Some("Home:5G".to_owned())
            } else {
                Some("Office".to_owned())
            }
        };

        // Empty scan under scan_restricted resolves connected_ssid from cols[3].
        let restricted = super::adapter_from_outputs(
            &super::split_terse("wlan0:wifi:connected:Home-Profile"),
            "",
            &saved,
            &resolver,
            Some(UnavailableReason::PermissionDenied),
        );
        assert_eq!(restricted.connected_ssid.as_deref(), Some("Home:5G"));
        assert_eq!(
            restricted.scan_restricted,
            Some(UnavailableReason::PermissionDenied)
        );

        // Without scan_restricted, an empty scan does not fabricate connected_ssid.
        let unrestricted = super::adapter_from_outputs(
            &super::split_terse("wlan0:wifi:connected:Home-Profile"),
            "",
            &saved,
            &resolver,
            None,
        );
        assert_eq!(unrestricted.connected_ssid, None);

        // Duplicate profile display names stay ambiguous even under scan_restricted.
        let dup_saved = saved_wifi_profiles(&format!("{UUID_A}:wifi:Dup\n{UUID_B}:wifi:Dup\n"));
        let ambiguous = super::adapter_from_outputs(
            &super::split_terse("wlan0:wifi:connected:Dup"),
            "",
            &dup_saved,
            &resolver,
            Some(UnavailableReason::PermissionDenied),
        );
        assert_eq!(ambiguous.connected_ssid, None);
    }
}
