use super::PlatformState;
use std::mem::size_of;
use windows::core::{w, Owned};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HANDLE};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

pub(super) fn elevation() -> PlatformState {
    let mut token = HANDLE::default();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.is_err() {
        return PlatformState::Unknown;
    }
    let token = unsafe { Owned::new(token) };
    let mut info = TOKEN_ELEVATION::default();
    let expected = size_of::<TOKEN_ELEVATION>() as u32;
    let mut written = 0;
    let result = unsafe {
        GetTokenInformation(
            *token,
            TokenElevation,
            Some(std::ptr::addr_of_mut!(info).cast()),
            expected,
            &mut written,
        )
    };
    if result.is_err() || written != expected {
        PlatformState::Unknown
    } else if info.TokenIsElevated != 0 {
        PlatformState::Enabled
    } else {
        PlatformState::Disabled
    }
}

// Scope is this named HKCU Run value exclusively. Do not inspect unrelated
// registrations, attempt to execute a command, or conflate this with OS startup policy.
pub(super) fn registration() -> PlatformState {
    let mut buf = vec![0u16; 32768];
    let mut bytes = (buf.len() * size_of::<u16>()) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
            w!("ProxyFilterGUI"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if result == ERROR_FILE_NOT_FOUND {
        return PlatformState::Disabled;
    }
    if result != ERROR_SUCCESS || !bytes.is_multiple_of(2) {
        return PlatformState::Unknown;
    }
    buf.truncate(bytes as usize / 2);
    if buf.pop() != Some(0) || buf.contains(&0) {
        return PlatformState::Unknown;
    }
    let Ok(command) = String::from_utf16(&buf) else {
        return PlatformState::Unknown;
    };
    let Some(exe) = std::env::current_exe()
        .ok()
        .and_then(|p| p.into_os_string().into_string().ok())
    else {
        return PlatformState::Unknown;
    };
    registration_for(&command, &exe)
}

fn registration_for(command: &str, exe: &str) -> PlatformState {
    let command = command.trim();
    let program = if let Some(tail) = command.strip_prefix('"') {
        let Some((path, args)) = tail.split_once('"') else {
            return PlatformState::Unknown;
        };
        if !args.is_empty() && !args.starts_with([' ', '\t']) {
            return PlatformState::Unknown;
        }
        path
    } else {
        command.split_ascii_whitespace().next().unwrap_or_default()
    };
    if !program.is_empty() && program.eq_ignore_ascii_case(exe) {
        PlatformState::Enabled
    } else {
        // A different build, an ambiguous unquoted path or an unrelated value.
        PlatformState::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_matching_program_counts_as_registered() {
        let exe = r"C:\User Apps\proxyfilter.exe";
        assert_eq!(
            registration_for(&format!("\"{exe}\" --headless"), exe),
            PlatformState::Enabled
        );
        for cmd in [
            exe.to_owned(),
            format!("\"{exe}\".other"),
            format!("cmd /c {exe}"),
            format!("\"{exe}"),
        ] {
            assert_eq!(registration_for(&cmd, exe), PlatformState::Unknown);
        }
    }
}
