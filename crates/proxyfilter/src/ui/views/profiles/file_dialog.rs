//! Cross-platform native open/save file dialogs: Windows uses `comdlg32.dll`
//! with format filters; Linux (XDG Desktop Portal) and macOS (`NSOpenPanel` /
//! `NSSavePanel`) use GPUI's native platform prompts.
use gpui_kit::{App, Task};
use std::path::PathBuf;

/// Outcome of an OS file picker request.
pub(in crate::ui) enum DialogOutcome {
    Selected(PathBuf),
    Cancelled,
    Unavailable,
}

impl DialogOutcome {
    /// Cancellation never writes a file. A missing native picker must not
    /// silently replace an earlier export at a guessed destination.
    pub(in crate::ui) fn into_path(self) -> anyhow::Result<Option<PathBuf>> {
        match self {
            Self::Selected(path) => Ok(Some(path)),
            Self::Cancelled => Ok(None),
            Self::Unavailable => Err(crate::problem::Problem::new(
                crate::i18n::profiles::file_dialog_unavailable,
                "PF5305",
            )
            .into()),
        }
    }
}

/// The native window handle the Windows dialogs are owned by (0 elsewhere).
/// An owned dialog stays above the app window and disables it while open, so
/// the profile editor cannot be changed underneath a pending import or export.
pub(in crate::ui) fn owner_of(window: &gpui_kit::Window) -> isize {
    #[cfg(windows)]
    {
        crate::ui::appearance::win32_hwnd(window).map_or(0, |hwnd| hwnd as isize)
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        0
    }
}

/// Map the raw result of a comdlg32 call. A refusal with error code 0 is the
/// user cancelling; any other code (bad flags, path longer than the buffer) is
/// a dialog failure that must not look like a cancel.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn classify_common_dialog(
    accepted: bool,
    extended_error: u32,
    path: Option<PathBuf>,
) -> DialogOutcome {
    match (accepted, extended_error, path) {
        (true, _, Some(path)) => DialogOutcome::Selected(path),
        (true, _, None) | (false, 0, _) => DialogOutcome::Cancelled,
        (false, _, _) => DialogOutcome::Unavailable,
    }
}

/// Prompt the user to choose a profile file to import.
pub(in crate::ui) fn prompt_open_file(
    prompt: &'static str,
    owner: isize,
    cx: &App,
) -> Task<DialogOutcome> {
    #[cfg(windows)]
    {
        let _ = prompt;
        cx.background_executor().spawn(async move {
            let filter = format!(
                "TOML (*.toml)\0*.toml\0JSON (*.json)\0*.json\0{} (*.yaml;*.yml)\0*.yaml;*.yml\0{} (*.ppx)\0*.ppx\0*.*\0*.*\0\0",
                "Clash YAML", "Proxifier PPX"
            );
            win32::open_dialog(owner, &filter, "toml")
        })
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (prompt, owner);
        // Asked now, while the browser still counts this as the user's click.
        let picked = crate::core::pick_file();
        cx.background_executor().spawn(async move {
            picked
                .await
                .map_or(DialogOutcome::Cancelled, DialogOutcome::Selected)
        })
    }
    #[cfg(not(any(windows, target_arch = "wasm32")))]
    {
        let _ = owner;
        let rx = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.background_executor().spawn(async move {
            match rx.await {
                Ok(Ok(Some(paths))) => match <[PathBuf; 1]>::try_from(paths) {
                    Ok([path]) => DialogOutcome::Selected(path),
                    Err(_) => DialogOutcome::Unavailable,
                },
                Ok(Ok(None)) => DialogOutcome::Cancelled,
                Ok(Err(_)) | Err(_) => DialogOutcome::Unavailable,
            }
        })
    }
}

/// Prompt the user for a destination path when exporting canonical TOML.
pub(in crate::ui) fn prompt_save_toml_file(
    initial_dir: PathBuf,
    default_name: String,
    owner: isize,
    cx: &App,
) -> Task<DialogOutcome> {
    #[cfg(windows)]
    {
        let _ = initial_dir;
        cx.background_executor().spawn(async move {
            let filter = "TOML (*.toml)\0*.toml\0*.*\0*.*\0\0";
            win32::save_dialog(owner, filter, "toml", &default_name)
        })
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (initial_dir, owner);
        // The browser chooses where downloads go; only the name matters.
        cx.background_executor()
            .spawn(async move { DialogOutcome::Selected(default_name.into()) })
    }
    #[cfg(not(any(windows, target_arch = "wasm32")))]
    {
        let _ = owner;
        let rx = cx.prompt_for_new_path(&initial_dir, Some(&default_name));
        cx.background_executor().spawn(async move {
            match rx.await {
                Ok(Ok(Some(path))) => DialogOutcome::Selected(path),
                Ok(Ok(None)) => DialogOutcome::Cancelled,
                Ok(Err(_)) | Err(_) => DialogOutcome::Unavailable,
            }
        })
    }
}

/// Where to save a new file: `None` when there is no dialog to ask with,
/// `Some(None)` when the user cancels.
pub(in crate::ui) fn prompt_new_path(
    initial_dir: &std::path::Path,
    name: &str,
    cx: &App,
) -> impl std::future::Future<Output = Option<Option<PathBuf>>> {
    #[cfg(target_arch = "wasm32")]
    let answer = {
        let _ = (initial_dir, cx);
        std::future::ready(Some(Some(PathBuf::from(name))))
    };
    #[cfg(not(target_arch = "wasm32"))]
    let answer = {
        let picked = cx.prompt_for_new_path(initial_dir, Some(name));
        async move { picked.await.ok().and_then(Result::ok) }
    };
    answer
}

#[cfg(windows)]
mod win32 {
    use std::ffi::{c_void, OsString};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::PathBuf;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    #[repr(C)]
    struct OpenFileNameW {
        l_struct_size: u32,
        hwnd_owner: isize,
        h_instance: isize,
        lpstr_filter: *const u16,
        lpstr_custom_filter: *mut u16,
        n_max_cust_filter: u32,
        n_filter_index: u32,
        lpstr_file: *mut u16,
        n_max_file: u32,
        lpstr_file_title: *mut u16,
        n_max_file_title: u32,
        lpstr_initial_dir: *const u16,
        lpstr_title: *const u16,
        flags: u32,
        n_file_offset: u16,
        n_file_extension: u16,
        lpstr_def_ext: *const u16,
        l_cust_data: isize,
        lpfn_hook: isize,
        lp_template_name: *const u16,
        pv_reserved: *mut c_void,
        dw_reserved: u32,
        flags_ex: u32,
    }

    type ComdlgFn = unsafe extern "system" fn(*mut OpenFileNameW) -> i32;
    type ErrorFn = unsafe extern "system" fn() -> u32;

    const OFN_OVERWRITEPROMPT: u32 = 0x0000_0002;
    const OFN_NOCHANGEDIR: u32 = 0x0000_0008;
    const OFN_PATHMUSTEXIST: u32 = 0x0000_0800;
    const OFN_FILEMUSTEXIST: u32 = 0x0000_1000;
    const OFN_EXPLORER: u32 = 0x0008_0000;

    fn wide_z(s: &str) -> Vec<u16> {
        let mut out: Vec<u16> = std::ffi::OsStr::new(s).encode_wide().collect();
        if out.last() != Some(&0) {
            out.push(0);
        }
        out
    }

    struct ComdlgProcs {
        open: Option<ComdlgFn>,
        save: Option<ComdlgFn>,
        error: Option<ErrorFn>,
    }

    fn procs() -> &'static ComdlgProcs {
        static PROCS: std::sync::OnceLock<ComdlgProcs> = std::sync::OnceLock::new();
        PROCS.get_or_init(|| {
            let lib = wide_z("comdlg32.dll");
            // Loaded once for the lifetime of the process so repeated file
            // dialogs never leak `LoadLibraryW` module reference counts.
            let module = unsafe { LoadLibraryW(lib.as_ptr()) };
            if module.is_null() {
                return ComdlgProcs {
                    open: None,
                    save: None,
                    error: None,
                };
            }
            unsafe {
                let open = GetProcAddress(module, c"GetOpenFileNameW".as_ptr().cast()).map(|p| {
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, ComdlgFn>(p)
                });
                let save = GetProcAddress(module, c"GetSaveFileNameW".as_ptr().cast()).map(|p| {
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, ComdlgFn>(p)
                });
                let error =
                    GetProcAddress(module, c"CommDlgExtendedError".as_ptr().cast()).map(|p| {
                        std::mem::transmute::<unsafe extern "system" fn() -> isize, ErrorFn>(p)
                    });
                ComdlgProcs { open, save, error }
            }
        })
    }

    fn load_error_proc() -> Option<ErrorFn> {
        procs().error
    }

    pub(super) fn open_dialog(owner: isize, filter: &str, def_ext: &str) -> super::DialogOutcome {
        let Some(proc) = procs().open else {
            return super::DialogOutcome::Unavailable;
        };
        run_dialog(
            proc,
            owner,
            filter,
            def_ext,
            "",
            OFN_EXPLORER | OFN_PATHMUSTEXIST | OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR,
        )
    }

    pub(super) fn save_dialog(
        owner: isize,
        filter: &str,
        def_ext: &str,
        default_name: &str,
    ) -> super::DialogOutcome {
        let Some(proc) = procs().save else {
            return super::DialogOutcome::Unavailable;
        };
        run_dialog(
            proc,
            owner,
            filter,
            def_ext,
            default_name,
            OFN_EXPLORER | OFN_PATHMUSTEXIST | OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR,
        )
    }

    fn run_dialog(
        func: ComdlgFn,
        owner: isize,
        filter: &str,
        def_ext: &str,
        initial_file: &str,
        flags: u32,
    ) -> super::DialogOutcome {
        let filter_w: Vec<u16> = std::ffi::OsStr::new(filter).encode_wide().collect();
        let def_w = wide_z(def_ext);
        let mut file_buf = vec![0u16; 32768];
        if !initial_file.is_empty() {
            let init: Vec<u16> = std::ffi::OsStr::new(initial_file).encode_wide().collect();
            let copy_len = init.len().min(file_buf.len() - 1);
            file_buf[..copy_len].copy_from_slice(&init[..copy_len]);
        }
        // Never pass a main-UI-thread `HWND` to a comdlg32 modal dialog running
        // on a worker thread: cross-thread modal disablement and message pumping
        // can deadlock on focus, activation, or window close.
        let _ = owner;
        let mut ofn = OpenFileNameW {
            l_struct_size: std::mem::size_of::<OpenFileNameW>() as u32,
            hwnd_owner: 0,
            h_instance: 0,
            lpstr_filter: filter_w.as_ptr(),
            lpstr_custom_filter: null_mut(),
            n_max_cust_filter: 0,
            n_filter_index: 1,
            lpstr_file: file_buf.as_mut_ptr(),
            n_max_file: file_buf.len() as u32,
            lpstr_file_title: null_mut(),
            n_max_file_title: 0,
            lpstr_initial_dir: null(),
            lpstr_title: null(),
            flags,
            n_file_offset: 0,
            n_file_extension: 0,
            lpstr_def_ext: def_w.as_ptr(),
            l_cust_data: 0,
            lpfn_hook: 0,
            lp_template_name: null(),
            pv_reserved: null_mut(),
            dw_reserved: 0,
            flags_ex: 0,
        };
        let accepted = unsafe { func(&mut ofn) } != 0;
        // 0 means the user cancelled; anything else is a real dialog failure.
        let extended_error = if accepted {
            0
        } else {
            load_error_proc().map_or(0, |error| unsafe { error() })
        };
        let nul = file_buf.iter().position(|&c| c == 0).unwrap_or(0);
        let path = (nul != 0).then(|| PathBuf::from(OsString::from_wide(&file_buf[..nul])));
        super::classify_common_dialog(accepted, extended_error, path)
    }
}

#[cfg(test)]
mod tests {
    use super::{classify_common_dialog, DialogOutcome};
    use crate::problem::Problem;

    #[test]
    fn a_refused_common_dialog_is_a_cancel_only_without_an_error_code() {
        let path = std::path::PathBuf::from("a.toml");
        assert!(matches!(
            classify_common_dialog(true, 0, Some(path.clone())),
            DialogOutcome::Selected(p) if p == path
        ));
        assert!(matches!(
            classify_common_dialog(false, 0, None),
            DialogOutcome::Cancelled
        ));
        // FNERR_BUFFERTOOSMALL and friends must surface as a failure.
        assert!(matches!(
            classify_common_dialog(false, 0x3003, None),
            DialogOutcome::Unavailable
        ));
        assert!(matches!(
            classify_common_dialog(true, 0, None),
            DialogOutcome::Cancelled
        ));
    }

    #[test]
    fn only_a_user_selection_can_provide_a_path() {
        let choice = std::path::PathBuf::from("chosen.toml");
        assert_eq!(
            DialogOutcome::Selected(choice.clone()).into_path().unwrap(),
            Some(choice)
        );
        assert!(DialogOutcome::Cancelled.into_path().unwrap().is_none());
        let error = DialogOutcome::Unavailable.into_path().unwrap_err();
        assert_eq!(Problem::from_error(&error).code(), "PF5305");
    }
}
