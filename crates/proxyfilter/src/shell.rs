//! The window for computers the desktop window cannot run on (Windows 7, 8 and
//! older Windows 10): the same interface, in a browser window of its own.

use crate::core::UnifiedCore;
use crate::problem::Problem;
use anyhow::{anyhow, Context, Result};
use proxyfilter_engine::EngineStatus;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// A browser that ends sooner than this handed the window to another copy of
/// itself, or failed to start; its end says nothing about the user.
const HANDOVER: Duration = Duration::from_secs(5);

/// Run the program and show its window, unless `minimized`. A copy that is
/// already running only gets another window.
pub(crate) fn run(data_dir: PathBuf, minimized: bool) -> Result<()> {
    crate::web::keep_on();
    let result = start_with(None, &data_dir, minimized, None);
    if let Err(error) = &result {
        let problem = Problem::from_error(error);
        show(&format!("{problem} · {}", problem.code()));
    }
    result
}

/// Continue launching the browser shell after a verified elevated restart.
pub(crate) fn run_after_elevation(
    waited: Option<Result<Arc<UnifiedCore>>>,
    data_dir: PathBuf,
    auto_activate: Option<crate::elevation::ElevationTarget>,
) -> Result<()> {
    crate::web::keep_on();
    let result = start_with(waited, &data_dir, false, auto_activate);
    if let Err(error) = &result {
        let problem = Problem::from_error(error);
        show(&format!("{problem} · {}", problem.code()));
    }
    result
}

fn start_with(
    waited: Option<Result<Arc<UnifiedCore>>>,
    data_dir: &Path,
    minimized: bool,
    auto_activate: Option<crate::elevation::ElevationTarget>,
) -> Result<()> {
    let booted = match waited {
        Some(Ok(core)) => Ok(Some(core)),
        Some(Err(err)) => Err(err),
        None => boot(data_dir),
    };
    let core = match booted {
        Ok(Some(core)) => core,
        // The passphrase prompt was closed.
        Ok(None) => return Ok(()),
        // A sign-in start beside a running copy has nothing to show.
        Err(error) if minimized && Problem::from_error(&error).code() == "PF1001" => {
            return Ok(());
        }
        Err(error) if Problem::from_error(&error).code() == "PF1001" => {
            // The running copy follows the saved settings within a few seconds.
            let (link, turned_on) = crate::web::cli::sign_in_link(data_dir)?;
            if turned_on {
                std::thread::sleep(Duration::from_secs(4));
            }
            if matches!(open(&link, data_dir)?, Opened::NoBrowser) {
                inform(crate::i18n::web::needs_browser());
            }
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    #[cfg(windows)]
    core.stop_on_session_end();
    #[cfg(unix)]
    core.stop_on_signal();

    if let Some(target) = auto_activate {
        if proxyfilter_engine::is_process_elevated() {
            let outcome = match target {
                crate::elevation::ElevationTarget::ElevateOnly => Ok(()),
                crate::elevation::ElevationTarget::Engine(mode) => {
                    core.switch_engine(mode).and_then(|()| {
                        if core.engine_status() != EngineStatus::Running {
                            core.start_engine()
                        } else {
                            Ok(())
                        }
                    })
                }
                crate::elevation::ElevationTarget::StartActiveEngine => core.start_engine(),
            };
            if let Err(err) = outcome {
                tracing::warn!(%err, "post-elevation activation failed in web-shell");
            }
        }
    }

    let mut wanted = core.web_settings();
    wanted.enabled = true;
    core.save_web_settings(wanted)
        .map_err(|error| anyhow!("{error:?}"))
        .context(Problem::new(crate::i18n::web::save_failed, "PF1110"))?;
    let (link, _) = crate::web::cli::sign_in_link(data_dir)?;

    let server = crate::ipc::serve_headless(&core);
    // The icon next to the clock brings the window back and ends the program.
    #[cfg(windows)]
    let tray = tray_icon(&core, data_dir);
    #[cfg(windows)]
    let has_tray = tray.as_ref().is_some_and(crate::tray::TrayHandle::visual);
    #[cfg(not(windows))]
    let has_tray = false;
    if minimized {
        crate::core::startup_scripts::spawn_boot_scripts(data_dir.to_owned(), false);
    } else {
        show_window(&core, data_dir, &link, has_tray)?;
    }
    core.wait_for_quit();
    // The window of the browser that ships with the program goes with it.
    #[cfg(windows)]
    crate::quit::end_bundled_browser();
    #[cfg(windows)]
    drop(tray);
    drop(server);
    core.shutdown()
}

#[cfg(windows)]
fn tray_icon(core: &Arc<UnifiedCore>, data_dir: &Path) -> Option<crate::tray::TrayHandle> {
    use crate::tray::{TrayEvent, TrayHandle, TrayLabels};
    let (events, received) = std::sync::mpsc::channel();
    let labels = TrayLabels {
        tip: "ProxyFilterGUI",
        open: crate::i18n::shell::tray_open(),
        // The window belongs to the browser, which closes it itself.
        hide: "",
        restart_gui: "",
        exit: crate::i18n::shell::tray_exit(),
    };
    let handle = TrayHandle::spawn(labels, crate::tray::instance_tag(data_dir), events)?;
    let core = Arc::downgrade(core);
    let data_dir = data_dir.to_owned();
    std::thread::Builder::new()
        .name("proxyfilter-tray-events".into())
        .spawn(move || {
            for event in received {
                let Some(core) = core.upgrade() else {
                    break;
                };
                match event {
                    TrayEvent::Show(_) | TrayEvent::RestartGui => {
                        let shown = crate::web::cli::sign_in_link(&data_dir)
                            .and_then(|(link, _)| show_window(&core, &data_dir, &link, true));
                        if let Err(error) = shown {
                            let problem = Problem::from_error(&error);
                            show(&format!("{problem} · {}", problem.code()));
                        }
                    }
                    TrayEvent::Hide => {}
                    TrayEvent::Exit => core.request_exit(),
                }
            }
        })
        .ok()?;
    Some(handle)
}

/// Open a window and follow it, or say what is missing to show one.
fn show_window(core: &Arc<UnifiedCore>, data_dir: &Path, link: &str, tray: bool) -> Result<()> {
    match open(link, data_dir)? {
        Opened::Window(window) => watch(window, core, data_dir.to_owned(), tray),
        Opened::Elsewhere => {}
        // With an icon to come back to, keep running while a browser is installed.
        Opened::NoBrowser if tray => {
            static SAYING: AtomicBool = AtomicBool::new(false);
            if !SAYING.swap(true, Ordering::AcqRel) {
                std::thread::spawn(|| {
                    inform(crate::i18n::web::needs_browser());
                    SAYING.store(false, Ordering::Release);
                });
            }
        }
        Opened::NoBrowser => {
            inform(crate::i18n::web::needs_browser());
            core.request_exit();
        }
    }
    Ok(())
}

/// Open the profile, asking for its passphrase when it is encrypted and no
/// passphrase file is named. `None` when the user gives up.
fn boot(data_dir: &Path) -> Result<Option<Arc<UnifiedCore>>> {
    let from_file = crate::core::passphrase::env_passphrase_file()
        .map(|path| crate::core::passphrase::read_passphrase_file(Path::new(&path)));
    let mut passphrase = from_file.transpose()?;
    let asks = passphrase.is_none();
    loop {
        let error = match UnifiedCore::boot_desktop_with_passphrase(
            data_dir.to_owned(),
            passphrase.as_deref().map(String::as_str),
        ) {
            Ok(core) => return Ok(Some(core)),
            Err(error) => error,
        };
        // Locked, a wrong passphrase, or one that cannot be one.
        let code = Problem::from_error(&error).code();
        if !asks || !matches!(code, "PF1040" | "PF1041" | "PF1045") {
            return Err(error);
        }
        passphrase = match ask((code != "PF1040").then(|| Problem::from_error(&error)))? {
            Some(typed) => Some(typed),
            None => return Ok(None),
        };
    }
}

/// The system's own password box: there is no window of ours yet.
#[cfg(windows)]
fn ask(wrong: Option<Problem>) -> Result<Option<Zeroizing<String>>> {
    use windows_sys::Win32::Security::Credentials::{
        CredUIPromptForCredentialsW, CREDUI_FLAGS_ALWAYS_SHOW_UI, CREDUI_FLAGS_DO_NOT_PERSIST,
        CREDUI_FLAGS_GENERIC_CREDENTIALS, CREDUI_FLAGS_KEEP_USERNAME, CREDUI_INFOW,
    };
    const CANCELLED: u32 = windows_sys::Win32::Foundation::ERROR_CANCELLED;
    let wide = |text: &str| text.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let mut message = crate::i18n::encryption::unlock_subtitle().to_owned();
    if let Some(problem) = wrong {
        message = format!("{problem} · {}\n{message}", problem.code());
    }
    let (message, title) = (
        wide(&message),
        wide(crate::i18n::encryption::unlock_title()),
    );
    let info = CREDUI_INFOW {
        cbSize: std::mem::size_of::<CREDUI_INFOW>() as u32,
        hwndParent: std::ptr::null_mut(),
        pszMessageText: message.as_ptr(),
        pszCaptionText: title.as_ptr(),
        hbmBanner: std::ptr::null_mut(),
    };
    let target = wide("ProxyFilterGUI");
    // The box wants a user name too; ours is fixed.
    let mut user = [0u16; 64];
    user[..target.len()].copy_from_slice(&target);
    let mut typed = Zeroizing::new(vec![0u16; 512]);
    // SAFETY: every string is null-terminated and outlives the call, and each
    // buffer is passed with its own length.
    let outcome = unsafe {
        CredUIPromptForCredentialsW(
            &info,
            target.as_ptr(),
            std::ptr::null(),
            0,
            user.as_mut_ptr(),
            user.len() as u32,
            typed.as_mut_ptr(),
            typed.len() as u32,
            std::ptr::null_mut(),
            CREDUI_FLAGS_GENERIC_CREDENTIALS
                | CREDUI_FLAGS_ALWAYS_SHOW_UI
                | CREDUI_FLAGS_DO_NOT_PERSIST
                | CREDUI_FLAGS_KEEP_USERNAME,
        )
    };
    match outcome {
        0 => {
            let end = typed.iter().position(|&c| c == 0).unwrap_or(typed.len());
            Ok(Some(Zeroizing::new(String::from_utf16_lossy(
                &typed[..end],
            ))))
        }
        CANCELLED => Ok(None),
        code => Err(anyhow!("CredUIPromptForCredentialsW: {code}"))
            .context(Problem::new(crate::i18n::encryption::err_locked, "PF1040")),
    }
}

/// Elsewhere only a terminal can ask; nothing ships this window there.
#[cfg(not(windows))]
fn ask(_: Option<Problem>) -> Result<Option<Zeroizing<String>>> {
    crate::core::passphrase::resolve_cli_passphrase(false).map(Some)
}

/// Closing the window leaves the program running when the user keeps it on close
/// and there is a way back: the tray icon, or traffic it is still carrying.
fn watch(mut window: Child, core: &Arc<UnifiedCore>, data_dir: PathBuf, tray: bool) {
    let core = Arc::downgrade(core);
    let _ = std::thread::Builder::new()
        .name("proxyfilter-window-watch".into())
        .spawn(move || {
            let opened = Instant::now();
            if window.wait().is_err() || opened.elapsed() < HANDOVER {
                return;
            }
            let Some(core) = core.upgrade() else {
                return;
            };
            let carrying =
                core.running_ports() > 0 || core.engine_status() != EngineStatus::Stopped;
            if !((tray || carrying) && keeps_running(&data_dir)) {
                core.request_exit();
            }
        });
}

/// The window's "keep running when closed" choice, on by default.
fn keeps_running(data_dir: &Path) -> bool {
    std::fs::read_to_string(data_dir.join("ui_prefs.toml")).map_or(true, |text| {
        !text.lines().any(|line| {
            line.split_once('=')
                .is_some_and(|(key, value)| key.trim() == "close_to_tray" && value.contains("no"))
        })
    })
}

enum Opened {
    /// A window of its own; the process ends with it.
    Window(Child),
    /// The default browser was asked instead.
    Elsewhere,
    /// Only Internet Explorer is here, which cannot show the window.
    NoBrowser,
}

/// The browser that ships beside the program (the Windows 7 installer with a
/// browser inside). It is Chromium, only ever used for this window.
fn bundled_browser() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    #[cfg(windows)]
    let folder = crate::BROWSER_FOLDER;
    #[cfg(not(windows))]
    let folder = "browser";
    let browser = exe.parent()?.join(folder).join("chrome.exe");
    browser.is_file().then_some(browser)
}

/// The bundled browser only ever shows this program's own page: it can reach
/// this computer and nothing else (no proxy, no other host name or address, no
/// updates or reports of its own).
/// Without a usable graphics card it may draw with the processor.
///
/// Its sandbox is off. With it on, pages never load on newer Windows, and since
/// the only page is our own there is no stranger's content to contain.
/// `--test-type` keeps the browser from putting a warning bar about that over
/// the window.
const LOCAL_ONLY: [&str; 11] = [
    "--no-proxy-server",
    "--host-resolver-rules=MAP * ~NOTFOUND , EXCLUDE 127.0.0.1",
    "--disable-background-networking",
    "--disable-component-update",
    "--disable-sync",
    "--disable-breakpad",
    "--no-pings",
    "--ignore-gpu-blocklist",
    "--enable-unsafe-swiftshader",
    "--no-sandbox",
    "--test-type",
];

/// The 64-bit bundled browser dies at random as this page starts when it
/// optimises the page's WebAssembly (about one start in two on Windows Server
/// 2025, never in thirty with the baseline compiler alone).
const STEADY_64: &str = "--js-flags=--liftoff-only";

/// Show `link` in a browser window of its own.
fn open(link: &str, data_dir: &Path) -> Result<Opened> {
    let bundled = bundled_browser();
    let mut extra = Vec::new();
    // A newer browser's profile cannot be read by an older one, so the bundled
    // one and the installed one keep their own.
    let mut profile = "web-shell";
    if bundled.is_some() {
        profile = "web-shell-bundled";
        extra.extend(LOCAL_ONLY);
        if cfg!(target_pointer_width = "64") {
            extra.push(STEADY_64);
        }
    }
    let Some(browser) = bundled.or_else(browser) else {
        if only_internet_explorer() {
            return Ok(Opened::NoBrowser);
        }
        open_default(link)?;
        return Ok(Opened::Elsewhere);
    };
    // A profile of its own: no extensions, and nothing shared with browsing.
    let child = Command::new(browser)
        .arg(format!("--app={link}"))
        .arg(format!(
            "--user-data-dir={}",
            data_dir.join(profile).display()
        ))
        .args(extra)
        .args([
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-extensions",
            "--disable-background-mode",
        ])
        .spawn()
        .context(Problem::new(crate::i18n::cli::window_error, "PF1107"))?;
    Ok(Opened::Window(child))
}

/// Whether web addresses open in Internet Explorer.
#[cfg(windows)]
fn only_internet_explorer() -> bool {
    use windows_sys::Win32::System::Registry::{HKEY_CLASSES_ROOT, HKEY_CURRENT_USER};
    const CHOICE: &str =
        r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\http\UserChoice";
    if let Some(chosen) = registry_text(HKEY_CURRENT_USER, CHOICE, "ProgId") {
        return chosen.starts_with("IE.");
    }
    registry_text(HKEY_CLASSES_ROOT, r"http\shell\open\command", "")
        .is_none_or(|command| command.to_ascii_lowercase().contains("iexplore"))
}

#[cfg(windows)]
fn registry_text(
    root: windows_sys::Win32::System::Registry::HKEY,
    key: &str,
    value: &str,
) -> Option<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, RRF_RT_REG_SZ};
    let (key, value) = (crate::wide(key), crate::wide(value));
    let mut text = [0u16; 1024];
    let mut bytes = std::mem::size_of_val(&text) as u32;
    // SAFETY: the names are NUL-terminated and `bytes` is the buffer's size.
    let status = unsafe {
        RegGetValueW(
            root,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            text.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if status != 0 {
        return None;
    }
    let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    Some(String::from_utf16_lossy(&text[..end]))
}

#[cfg(not(windows))]
fn only_internet_explorer() -> bool {
    false
}

/// Chrome or Edge; version 109 of either is the last for Windows 7 and 8.
#[cfg(windows)]
fn browser() -> Option<PathBuf> {
    let roots: Vec<PathBuf> = [
        "ProgramFiles",
        "ProgramW6432",
        "ProgramFiles(x86)",
        "LOCALAPPDATA",
    ]
    .iter()
    .filter_map(std::env::var_os)
    .map(PathBuf::from)
    .collect();
    [
        r"Google\Chrome\Application\chrome.exe",
        r"Microsoft\Edge\Application\msedge.exe",
    ]
    .iter()
    .flat_map(|program| roots.iter().map(move |root| root.join(program)))
    .find(|path| path.is_file())
}

#[cfg(not(windows))]
fn browser() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    [
        "google-chrome",
        "chromium",
        "chromium-browser",
        "microsoft-edge",
    ]
    .iter()
    .flat_map(|name| std::env::split_paths(&path).map(move |dir| dir.join(name)))
    .find(|candidate| candidate.is_file())
}

#[cfg(windows)]
fn open_default(link: &str) -> Result<()> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    let (verb, target) = (crate::wide("open"), crate::wide(link));
    // SAFETY: both strings are NUL-terminated and outlive the call.
    let code = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        )
    };
    anyhow::ensure!(
        code as usize > 32,
        Problem::new(crate::i18n::cli::window_error, "PF1107")
    );
    Ok(())
}

#[cfg(not(windows))]
fn open_default(link: &str) -> Result<()> {
    Command::new("xdg-open")
        .arg(link)
        .spawn()
        .context(Problem::new(crate::i18n::cli::window_error, "PF1107"))?;
    Ok(())
}

fn show(text: &str) {
    message(text, true);
}

fn inform(text: &str) {
    message(text, false);
}

fn message(text: &str, error: bool) {
    eprintln!("{text}");
    #[cfg(not(windows))]
    let _ = error;
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            MessageBoxW, MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND,
        };
        let icon = if error {
            MB_ICONERROR
        } else {
            MB_ICONINFORMATION
        };
        let (text, title) = (crate::wide(text), crate::wide("ProxyFilterGUI"));
        // SAFETY: both strings are NUL-terminated and outlive the call.
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                title.as_ptr(),
                MB_OK | MB_SETFOREGROUND | icon,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::keeps_running;

    #[test]
    fn closing_keeps_it_running_unless_the_user_said_not_to() {
        let dir = std::env::temp_dir().join(format!("pf-shell-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(keeps_running(&dir));
        std::fs::write(dir.join("ui_prefs.toml"), "close_to_tray = \"no\"\n").unwrap();
        assert!(!keeps_running(&dir));
        std::fs::write(dir.join("ui_prefs.toml"), "close_to_tray = \"yes\"\n").unwrap();
        assert!(keeps_running(&dir));
        std::fs::remove_dir_all(&dir).ok();
    }
}
