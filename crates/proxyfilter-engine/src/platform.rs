//! Minimal OS process diagnostics (elevation check & parent console attach).

/// Attach a GUI-subsystem executable to its invoking console for explicit CLI mode.
/// Fails if the caller has no console or the process is already attached.
#[cfg(windows)]
pub fn attach_parent_console() -> anyhow::Result<()> {
    use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS)?;
    }
    Ok(())
}

/// Returns true if the current process is running with elevated privileges
/// (Administrator token on Windows, effective UID 0 on Unix).
pub fn is_process_elevated() -> bool {
    #[cfg(windows)]
    {
        use std::mem::size_of;
        use windows::core::Owned;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::Security::{
            GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

        let mut token = HANDLE::default();
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.is_err() {
            return false;
        }
        let token = unsafe { Owned::new(token) };
        let mut info = TOKEN_ELEVATION::default();
        let expected = size_of::<TOKEN_ELEVATION>() as u32;
        let mut written = 0;
        let ok = unsafe {
            GetTokenInformation(
                *token,
                TokenElevation,
                Some(std::ptr::addr_of_mut!(info).cast()),
                expected,
                &mut written,
            )
        }
        .is_ok();
        ok && written == expected && info.TokenIsElevated != 0
    }
    #[cfg(unix)]
    {
        unsafe { libc::geteuid() == 0 }
    }
    #[cfg(not(any(windows, unix)))]
    {
        false
    }
}
