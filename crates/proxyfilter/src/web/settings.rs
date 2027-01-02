//! What the web console listens on, kept in `web.json` beside the profile.
//!
//! The file holds the access token and the entry path, so only its owner may
//! read it. It is not part of a profile: importing one never opens or moves
//! this port.

pub(crate) use super::types::{Invalid, WebSettings, DEFAULT_PORT};
use super::types::{MAX_ENTRY, MAX_PASSWORD_BYTES, MIN_ENTRY, MIN_PASSWORD_CHARS};
use proxyfilter_core::NetworkInterfaceInfo;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;

/// More sockets than this is a typo, not a setup.
const MAX_LISTENERS: usize = 32;
const FILE: &str = "web.json";
/// Hard upper bound for `web.json` to prevent OOM from oversized files or special nodes.
const MAX_WEB_SETTINGS_BYTES: usize = 64 * 1024;

/// Sockets to open, and saved adapters that have no usable address right now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Plan {
    pub listen: Vec<SocketAddr>,
    pub missing: Vec<String>,
}

impl Plan {
    /// Whether another machine can reach any of these sockets.
    #[cfg(test)]
    pub(crate) fn exposed(&self) -> bool {
        self.listen.iter().any(|addr| !addr.ip().is_loopback())
    }
}

fn entries(text: &str) -> impl Iterator<Item = &str> {
    // Chinese input methods type a full-width comma.
    text.split(|c: char| matches!(c, ',' | '，' | ';' | '；') || c.is_whitespace())
        .filter(|entry| !entry.is_empty())
}

pub(crate) fn parse_ports(text: &str) -> Result<Vec<u16>, Invalid> {
    let mut ports = Vec::new();
    for entry in entries(text) {
        match entry.parse::<u16>() {
            Ok(port) if port != 0 => {
                if !ports.contains(&port) {
                    ports.push(port);
                }
            }
            _ => return Err(Invalid::Port(entry.to_owned())),
        }
    }
    if ports.is_empty() {
        ports.push(DEFAULT_PORT);
    }
    Ok(ports)
}

/// The entry path as typed, without the slashes around it. Empty asks for a
/// random one.
pub(crate) fn parse_entry(text: &str) -> Result<String, Invalid> {
    let entry = text.trim().trim_matches('/');
    let plain = entry
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if entry.is_empty() || (plain && (MIN_ENTRY..=MAX_ENTRY).contains(&entry.len())) {
        Ok(entry.to_owned())
    } else {
        Err(Invalid::Entry(text.trim().to_owned()))
    }
}

/// 16 letters and digits, each equally likely.
pub(crate) fn random_entry() -> std::io::Result<String> {
    const LETTERS: &[u8; 36] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut entry = String::new();
    while entry.len() < 16 {
        let mut bytes = [0u8; 32];
        getrandom::getrandom(&mut bytes)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        // 252 is the last multiple of 36, so no letter is favoured.
        entry.extend(
            bytes
                .iter()
                .filter(|byte| **byte < 252)
                .map(|byte| char::from(LETTERS[usize::from(*byte) % 36]))
                .take(16 - entry.len()),
        );
    }
    Ok(entry)
}

/// Give the console the token and entry path it cannot work without; whether
/// anything was missing.
pub(crate) fn complete(settings: &mut WebSettings) -> std::io::Result<bool> {
    let mut changed = false;
    if settings.token.is_empty() {
        settings.token = super::auth::random_secret()?;
        changed = true;
    }
    let entry = parse_entry(&settings.entry).unwrap_or_default();
    let entry = if entry.is_empty() {
        random_entry()?
    } else {
        entry
    };
    if entry != settings.entry {
        settings.entry = entry;
        changed = true;
    }
    Ok(changed)
}

/// The hash to store for a newly chosen password; empty removes it.
pub(crate) fn hash_password(password: &str) -> Result<String, Option<Invalid>> {
    if password.is_empty() {
        return Ok(String::new());
    }
    if password.chars().count() < MIN_PASSWORD_CHARS || password.len() > MAX_PASSWORD_BYTES {
        return Err(Some(Invalid::Password));
    }
    proxyfilter_core::password::hash_password(password).map_err(|_| None)
}

fn parse_addresses(text: &str) -> Result<Vec<(IpAddr, Option<u16>)>, Invalid> {
    entries(text)
        .map(|entry| {
            let invalid = || Invalid::Address(entry.to_owned());
            if let Ok(socket) = entry.parse::<SocketAddr>() {
                return match socket.port() {
                    0 => Err(invalid()),
                    port => Ok((socket.ip(), Some(port))),
                };
            }
            let bare = entry
                .strip_prefix('[')
                .and_then(|rest| rest.strip_suffix(']'))
                .unwrap_or(entry);
            bare.parse::<IpAddr>()
                .map(|ip| (ip, None))
                .map_err(|_| invalid())
        })
        .collect()
}

fn adapter_ips(nic: &NetworkInterfaceInfo) -> impl Iterator<Item = IpAddr> + '_ {
    nic.ipv4
        .iter()
        .chain(&nic.ipv6)
        // Some platforms append the prefix length or a zone.
        .filter_map(|text| text.split(['/', '%']).next()?.parse::<IpAddr>().ok())
        // A link-local IPv6 address cannot be bound without its zone.
        .filter(|ip| !matches!(ip, IpAddr::V6(v6) if (v6.segments()[0] & 0xffc0) == 0xfe80))
}

/// Which sockets these settings stand for on this machine now.
///
/// This machine itself can always reach the console on every listed port, so
/// that naming one network card never locks the local browser out.
pub(crate) fn plan(settings: &WebSettings, nics: &[NetworkInterfaceInfo]) -> Result<Plan, Invalid> {
    let ports = parse_ports(&settings.ports)?;
    let mut wanted = Vec::new();
    for (ip, port) in parse_addresses(&settings.addresses)? {
        match port {
            Some(port) => wanted.push(SocketAddr::new(ip, port)),
            None => wanted.extend(ports.iter().map(|port| SocketAddr::new(ip, *port))),
        }
    }
    let mut missing = Vec::new();
    for id in &settings.adapters {
        let ips: Vec<_> = nics
            .iter()
            .filter(|nic| &nic.id == id && nic.is_up)
            .flat_map(adapter_ips)
            .collect();
        if ips.is_empty() {
            missing.push(id.clone());
        }
        for ip in ips {
            wanted.extend(ports.iter().map(|port| SocketAddr::new(ip, *port)));
        }
    }
    for port in &ports {
        wanted.push(SocketAddr::new(Ipv4Addr::LOCALHOST.into(), *port));
    }
    // `0.0.0.0` already contains every IPv4 address of that port.
    let any_v4: Vec<u16> = wanted
        .iter()
        .filter(|addr| addr.is_ipv4() && addr.ip().is_unspecified())
        .map(SocketAddr::port)
        .collect();
    wanted.retain(|addr| {
        !(addr.is_ipv4() && !addr.ip().is_unspecified() && any_v4.contains(&addr.port()))
    });
    // `[::]` goes first: where it takes IPv4 too, the later IPv4 sockets of its
    // port report "in use", which the server then knows to be covered.
    wanted.sort_by_key(|addr| !(addr.is_ipv6() && addr.ip().is_unspecified()));
    let mut listen = Vec::new();
    for addr in wanted {
        if !listen.contains(&addr) {
            listen.push(addr);
        }
    }
    if listen.len() > MAX_LISTENERS {
        return Err(Invalid::TooMany);
    }
    Ok(Plan { listen, missing })
}

pub(crate) fn load(data_dir: &Path) -> std::io::Result<WebSettings> {
    use std::io::Read;

    let path = data_dir.join(FILE);
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = match options.open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(WebSettings::default());
        }
        Err(error) => return Err(error),
    };
    crate::core::private_file::reject_symlink_handle(&file)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "web.json must be a regular file",
        ));
    }
    let mut bytes = Vec::new();
    file.take((MAX_WEB_SETTINGS_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_WEB_SETTINGS_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "web.json exceeds maximum size",
        ));
    }
    serde_json::from_slice(&bytes).map_err(std::io::Error::other)
}

/// Replace the file in one step, readable by its owner alone.
///
/// The staged file is always a new one with a unique name: the boot service
/// writes into a folder its user owns, where a link left under a fixed name
/// must not be followed.
pub(crate) fn save(data_dir: &Path, settings: &WebSettings) -> std::io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);
    let bytes = serde_json::to_vec_pretty(settings).map_err(std::io::Error::other)?;
    let (staged, mut file) = {
        let mut created = None;
        for _ in 0..64 {
            let candidate = data_dir.join(format!(
                ".{FILE}.{}-{}.tmp",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                const GENERIC_WRITE_WITH_DAC: u32 = 0x4000_0000 | 0x0004_0000;
                const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
                options
                    .access_mode(GENERIC_WRITE_WITH_DAC)
                    .share_mode(0)
                    .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
            }
            match options.open(&candidate) {
                Ok(file) => {
                    created = Some((candidate, file));
                    break;
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        created.ok_or_else(|| std::io::Error::from(std::io::ErrorKind::AlreadyExists))?
    };
    let written = crate::core::private_file::reject_symlink_handle(&file)
        .and_then(|()| crate::core::private_file::restrict_file_owner_only(&file))
        .and_then(|()| file.write_all(&bytes))
        .and_then(|()| {
            proxyfilter_core::config::give_to_folder_owner(&file, data_dir);
            file.sync_all()
        });
    drop(file);
    let result = written.and_then(|()| std::fs::rename(&staged, data_dir.join(FILE)));
    if result.is_err() {
        let _ = std::fs::remove_file(&staged);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nic(id: &str, up: bool, v4: &[&str], v6: &[&str]) -> NetworkInterfaceInfo {
        NetworkInterfaceInfo {
            id: id.into(),
            luid: 0,
            if_index: 1,
            name: id.into(),
            friendly_name: id.into(),
            ipv4: v4.iter().map(|ip| ip.to_string()).collect(),
            ipv6: v6.iter().map(|ip| ip.to_string()).collect(),
            gateway: None,
            mac: None,
            speed_mbps: 0,
            is_up: up,
            is_physical: true,
        }
    }

    fn settings(ports: &str, addresses: &str, adapters: &[&str]) -> WebSettings {
        WebSettings {
            ports: ports.into(),
            addresses: addresses.into(),
            adapters: adapters.iter().map(|id| id.to_string()).collect(),
            ..WebSettings::default()
        }
    }

    fn listened(plan: &Plan) -> Vec<String> {
        plan.listen.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_new_installation_is_off_and_local_only() {
        let settings = WebSettings::default();
        assert!(!settings.enabled);
        let plan = plan(&settings, &[]).unwrap();
        assert_eq!(listened(&plan), ["127.0.0.1:8815"]);
        assert!(!plan.exposed());
    }

    #[test]
    fn several_addresses_and_ports_are_separated_by_either_comma() {
        let plan = plan(
            &settings("8815, 9000", "192.168.1.5，10.0.0.2:7000,[fd00::1]", &[]),
            &[],
        )
        .unwrap();
        assert_eq!(
            listened(&plan),
            [
                "192.168.1.5:8815",
                "192.168.1.5:9000",
                "10.0.0.2:7000",
                "[fd00::1]:8815",
                "[fd00::1]:9000",
                "127.0.0.1:8815",
                "127.0.0.1:9000",
            ]
        );
        assert!(plan.exposed());
    }

    #[test]
    fn chosen_adapters_add_their_own_addresses() {
        let nics = [
            nic("lan", true, &["192.168.1.5/24"], &["fe80::1", "fd00::5"]),
            nic("wifi", false, &["10.0.0.9"], &[]),
        ];
        let plan = plan(&settings("8815", "", &["lan", "wifi", "gone"]), &nics).unwrap();
        assert_eq!(
            listened(&plan),
            ["192.168.1.5:8815", "[fd00::5]:8815", "127.0.0.1:8815"]
        );
        assert_eq!(plan.missing, ["wifi", "gone"]);
    }

    #[test]
    fn a_wildcard_replaces_the_single_addresses_of_its_port() {
        let plan = plan(&settings("8815", "192.168.1.5, 0.0.0.0", &[]), &[]).unwrap();
        assert_eq!(listened(&plan), ["0.0.0.0:8815"]);
        assert!(plan.exposed());
    }

    #[test]
    fn what_cannot_be_read_is_named() {
        let bad = |ports, addresses| plan(&settings(ports, addresses, &[]), &[]).unwrap_err();
        assert_eq!(bad("0", ""), Invalid::Port("0".into()));
        assert_eq!(bad("70000", ""), Invalid::Port("70000".into()));
        assert_eq!(
            bad("8815", "example.com"),
            Invalid::Address("example.com".into())
        );
        assert_eq!(
            bad("8815", "1.2.3.4:0"),
            Invalid::Address("1.2.3.4:0".into())
        );
        let many: Vec<_> = (1..=40).map(|port| port.to_string()).collect();
        assert_eq!(
            plan(&settings(&many.join(","), "", &[]), &[]),
            Err(Invalid::TooMany)
        );
    }

    #[test]
    fn an_entry_path_is_long_enough_and_made_of_plain_characters() {
        assert_eq!(parse_entry(" /my-Panel_01/ ").unwrap(), "my-Panel_01");
        assert_eq!(parse_entry("  ").unwrap(), "");
        for bad in [
            "short",
            "has space here",
            "../../../etc",
            "入口入口入口入口",
            "a/b/c/d/e/f",
        ] {
            assert_eq!(parse_entry(bad), Err(Invalid::Entry(bad.into())), "{bad}");
        }
        assert!(parse_entry(&"a".repeat(65)).is_err());
    }

    #[test]
    fn what_is_missing_is_made_once() {
        let mut wanted = WebSettings::default();
        assert!(complete(&mut wanted).unwrap());
        assert_eq!(wanted.token.len(), 64);
        assert_eq!(wanted.entry.len(), 16);
        assert_eq!(parse_entry(&wanted.entry).unwrap(), wanted.entry);
        let made = wanted.clone();
        assert!(!complete(&mut wanted).unwrap());
        assert_eq!(wanted, made);
        assert_ne!(random_entry().unwrap(), made.entry);
    }

    #[test]
    fn a_password_is_stored_hashed_and_a_short_one_is_refused() {
        let none = String::new();
        assert_eq!(hash_password(&none).unwrap(), "");
        let seven = &crate::web::made_up()[..7];
        assert_eq!(hash_password(seven), Err(Some(Invalid::Password)));
        assert_eq!(
            hash_password(&"a".repeat(1025)),
            Err(Some(Invalid::Password))
        );
        // Eight characters of three bytes each: the limit counts characters.
        let eight: String = crate::web::made_up()
            .chars()
            .take(8)
            .filter_map(|digit| char::from_u32(0x4e00 + u32::from(digit)))
            .collect();
        let stored = hash_password(&eight).unwrap();
        assert!(!stored.contains(&eight));
        assert!(proxyfilter_core::password::verify_password(&eight, &stored));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_left_under_the_staged_name_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let victim = dir.path().join("victim");
        std::fs::write(&victim, "keep").unwrap();
        std::os::unix::fs::symlink(&victim, dir.path().join("web.json.tmp")).unwrap();
        save(dir.path(), &WebSettings::default()).unwrap();
        assert_eq!(std::fs::read_to_string(victim).unwrap(), "keep");
        assert_eq!(load(dir.path()).unwrap(), WebSettings::default());
    }

    #[test]
    fn saved_settings_come_back_and_only_the_owner_can_read_them() {
        let dir = std::env::temp_dir().join(format!("pf-web-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let _ = std::fs::remove_file(dir.join(FILE));
        assert_eq!(load(&dir).unwrap(), WebSettings::default());
        let mut wanted = settings("9001", "127.0.0.2", &["lan"]);
        wanted.enabled = true;
        wanted.token = "secret".into();
        save(&dir, &wanted).unwrap();
        assert_eq!(load(&dir).unwrap(), wanted);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join(FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn load_rejects_oversized_web_json() {
        let dir = tempfile::tempdir().unwrap();
        let huge = vec![b' '; MAX_WEB_SETTINGS_BYTES + 1];
        std::fs::write(dir.path().join(FILE), huge).unwrap();
        let err = load(dir.path()).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    }

    #[cfg(unix)]
    #[test]
    fn load_rejects_symlink_and_fifo() {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;

        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("real.json");
        std::fs::write(&target, "{}").unwrap();
        let link = dir.path().join(FILE);
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(load(dir.path()).is_err());
        std::fs::remove_file(&link).unwrap();

        let c_path = CString::new(link.as_os_str().as_bytes()).unwrap();
        // SAFETY: `c_path` is NUL-terminated and creates a temporary FIFO inside tempdir.
        assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
        let err = load(dir.path()).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    }

    #[cfg(windows)]
    #[test]
    fn saved_web_settings_have_owner_only_protected_dacl_on_windows() {
        use std::os::windows::ffi::OsStrExt;
        use std::ptr::null_mut;
        use windows_sys::Win32::Foundation::LocalFree;
        use windows_sys::Win32::Security::Authorization::{
            ConvertSecurityDescriptorToStringSecurityDescriptorW, GetNamedSecurityInfoW,
            SDDL_REVISION_1, SE_FILE_OBJECT,
        };
        use windows_sys::Win32::Security::{DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR};

        let dir = tempfile::tempdir().unwrap();
        let mut wanted = settings("9001", "127.0.0.1", &[]);
        wanted.enabled = true;
        wanted.token = "secret".into();
        save(dir.path(), &wanted).unwrap();

        let path = dir.path().join(FILE);
        let path_w: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let sddl = unsafe {
            let mut sd: PSECURITY_DESCRIPTOR = null_mut();
            let status = GetNamedSecurityInfoW(
                path_w.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                &mut sd,
            );
            assert_eq!(status, 0);
            let mut str_ptr: *mut u16 = null_mut();
            let mut str_len = 0u32;
            let ok = ConvertSecurityDescriptorToStringSecurityDescriptorW(
                sd,
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION,
                &mut str_ptr,
                &mut str_len,
            );
            LocalFree(sd.cast());
            assert_ne!(ok, 0);
            let mut len = 0usize;
            while *str_ptr.add(len) != 0 {
                len += 1;
            }
            let out = String::from_utf16_lossy(std::slice::from_raw_parts(str_ptr, len));
            LocalFree(str_ptr.cast());
            out
        };
        assert!(
            sddl.starts_with("D:P"),
            "expected protected DACL on web.json, got {sddl}"
        );
        for forbidden in [";WD)", ";BU)", ";AU)"] {
            assert!(
                !sddl.contains(forbidden),
                "web.json DACL exposed {forbidden}: {sddl}"
            );
        }
        let leftover: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftover.is_empty(), "leftover tmp files: {leftover:?}");
    }
}
