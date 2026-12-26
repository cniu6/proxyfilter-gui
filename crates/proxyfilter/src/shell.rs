//! The window for computers the desktop window cannot run on (Windows 7, 8 and
//! older Windows 10): the same interface, in a browser window of its own.

use crate::core::UnifiedCore;
use crate::problem::Problem;
use anyhow::{anyhow, Context, Result};
use proxyfilter_engine::EngineStatus;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A browser that ends sooner than this handed the window to another copy of
/// itself, or failed to start; its end says nothing about the user.
const HANDOVER: Duration = Duration::from_secs(5);

/// Run the program and show its window, unless `minimized`. A copy that is
/// already running only gets another window.
pub(crate) fn run(data_dir: PathBuf, minimized: bool) -> Result<()> {
    crate::web::keep_on();
    let result = start(&data_dir, minimized);
    if let Err(error) = &result {
        let problem = Problem::from_error(error);
        show(&format!("{problem} · {}", problem.code()));
    }
    result
}

fn start(data_dir: &Path, minimized: bool) -> Result<()> {
    let core = match boot(data_dir) {
        Ok(core) => core,
        Err(error) if Problem::from_error(&error).code() == "PF1001" => {
            // The running copy follows the saved settings within a few seconds.
            let (link, turned_on) = crate::web::cli::sign_in_link(data_dir)?;
            if turned_on {
                std::thread::sleep(Duration::from_secs(4));
            }
            open(&link, data_dir)?;
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    #[cfg(windows)]
    core.stop_on_session_end();
    #[cfg(unix)]
    core.stop_on_signal();

    let mut wanted = core.web_settings();
    wanted.enabled = true;
    core.save_web_settings(wanted)
        .map_err(|error| anyhow!("{error:?}"))
        .context(Problem::new(crate::i18n::web::save_failed, "PF1110"))?;
    let (link, _) = crate::web::cli::sign_in_link(data_dir)?;

    let server = crate::ipc::serve_headless(&core);
    if minimized {
        crate::core::startup_scripts::spawn_boot_scripts(data_dir.to_owned(), false);
    } else if let Some(window) = open(&link, data_dir)? {
        watch(window, &core, data_dir.to_owned());
    }
    core.wait_for_quit();
    drop(server);
    core.shutdown()
}

fn boot(data_dir: &Path) -> Result<Arc<UnifiedCore>> {
    let encrypted = proxyfilter_core::PersistenceStore::new(data_dir)
        .is_encrypted()
        .unwrap_or(false);
    // There is no window to type a passphrase into before the program runs.
    let passphrase = encrypted
        .then(|| crate::core::passphrase::resolve_cli_passphrase(true))
        .transpose()?;
    UnifiedCore::boot_desktop_with_passphrase(
        data_dir.to_owned(),
        passphrase.as_deref().map(String::as_str),
    )
}

/// Closing the window ends the program, unless it is still carrying traffic
/// and the user keeps it running on close. It has no tray icon here: starting
/// it again brings a window back.
fn watch(mut window: Child, core: &Arc<UnifiedCore>, data_dir: PathBuf) {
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
            if !(carrying && keeps_running(&data_dir)) {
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

/// Show `link` in a browser window of its own. The returned process ends with
/// the window; `None` means the default browser was asked instead.
fn open(link: &str, data_dir: &Path) -> Result<Option<Child>> {
    let Some(browser) = browser() else {
        open_default(link)?;
        return Ok(None);
    };
    // A profile of its own: no extensions, and nothing shared with browsing.
    let child = Command::new(browser)
        .arg(format!("--app={link}"))
        .arg(format!(
            "--user-data-dir={}",
            data_dir.join("web-shell").display()
        ))
        .args([
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-extensions",
            "--disable-background-mode",
        ])
        .spawn()
        .context(Problem::new(crate::i18n::cli::window_error, "PF1107"))?;
    Ok(Some(child))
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
    eprintln!("{text}");
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
        let (text, title) = (crate::wide(text), crate::wide("ProxyFilterGUI"));
        // SAFETY: both strings are NUL-terminated and outlive the call.
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                title.as_ptr(),
                MB_OK | MB_ICONERROR,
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
