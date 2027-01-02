//! The web console: the same program, opened in a browser.
//!
//! Off by default and on this machine only until the user adds an address or
//! a network card. The process that owns the profile serves it.

#[cfg(feature = "console")]
mod api;
mod assets;
mod auth;
pub(crate) mod cli;
mod fonts;
mod origin;
mod server;
pub(crate) mod settings;
mod types;

use crate::core::UnifiedCore;
use parking_lot::Mutex;
use proxyfilter_core::ipc::{Request, RunMode};
use proxyfilter_core::NetworkInterfaceInfo;
use serde_json::Value;
use settings::{Plan, WebSettings};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
pub(crate) use types::WebError;
#[cfg(any(feature = "console", test))]
pub(crate) use types::WebStatus;

/// Whether this build carries the window's own page for browsers.
#[cfg(feature = "desktop")]
pub(crate) fn has_app() -> bool {
    assets::has_app()
}

/// Set where the console is the program's only window, so it stays on.
static KEEP_ON: AtomicBool = AtomicBool::new(false);

#[cfg(feature = "web-shell")]
pub(crate) fn keep_on() {
    KEEP_ON.store(true, Ordering::Release);
}

fn kept(mut settings: WebSettings) -> WebSettings {
    settings.enabled |= KEEP_ON.load(Ordering::Acquire);
    settings
}

/// How often the saved file is read again, for changes made by `proxyfilter web`.
const FILE_CHECK: Duration = Duration::from_secs(3);
/// File checks between two looks at the chosen network cards' addresses.
const CARD_CHECK_EVERY: u32 = 10;

/// The address that signs a browser on this computer in, once: what follows
/// '#' works a single time, so it does no harm on a command line. It has no
/// '=', at which Windows Explorer would split it and open a folder instead.
#[cfg(any(feature = "desktop", feature = "web-shell"))]
pub(crate) fn local_link(url: &str, token: &str) -> std::io::Result<String> {
    let ticket = auth::ticket(token, std::time::SystemTime::now())?;
    Ok(format!("{url}#ticket:{ticket}"))
}

fn access(settings: &WebSettings) -> auth::Access {
    auth::Access {
        token: settings.token.clone(),
        password: settings.password.clone(),
        entry: settings.entry.clone(),
    }
}

/// What a signed-in browser may ask. `None` is an unknown method.
pub(crate) trait Api: Send + Sync + 'static {
    /// `local` says the browser is on this computer.
    fn call(&self, method: &str, params: Value, local: bool) -> Option<Value>;

    /// Pre-serialized JSON reply so hot paths can skip building a `Value` DOM.
    fn call_json(&self, method: &str, params: Value, local: bool) -> Option<String> {
        self.call(method, params, local).map(|v| v.to_string())
    }
}

/// The open sockets and the signed-in browsers, owned by the core.
#[derive(Default)]
pub(crate) struct WebControl {
    state: Mutex<State>,
    sessions: Arc<auth::Sessions>,
    /// Set at shutdown so nothing opens the port again.
    closed: AtomicBool,
}

#[derive(Default)]
struct State {
    settings: WebSettings,
    plan: Plan,
    server: Option<server::Server>,
    /// Saved settings that could not be applied, reported once.
    refused: Option<WebSettings>,
}

impl State {
    #[cfg(any(feature = "console", test))]
    fn status(&self) -> WebStatus {
        let Some(server) = &self.server else {
            return WebStatus::default();
        };
        WebStatus {
            entry: self.settings.entry.clone(),
            listening: server.listening.clone(),
            failed: server.failed.clone(),
            missing_adapters: self.plan.missing.clone(),
            exposed: server.listening.iter().any(|addr| !addr.ip().is_loopback()),
        }
    }

    /// Close what is open and open what `plan` asks for.
    fn open(
        &mut self,
        plan: Plan,
        sessions: &Arc<auth::Sessions>,
        closed: &AtomicBool,
        api: Arc<dyn Api>,
    ) -> Result<(), WebError> {
        sessions.set_access(access(&self.settings));
        let wanted = self.settings.enabled && !closed.load(Ordering::Acquire);
        // Sockets that stay the same stay open, so that the browser which
        // asked for a change still gets its answer.
        let unchanged = self.plan == plan
            && self
                .server
                .as_ref()
                .is_some_and(|open| open.failed.is_empty());
        if wanted && unchanged {
            return Ok(());
        }
        // The old sockets have to be free before the same ones are bound.
        self.server = None;
        if wanted {
            let server = server::Server::start(&plan.listen, sessions.clone(), api)
                .map_err(|error| WebError::Start(error.to_string()))?;
            for addr in &server.listening {
                tracing::info!(%addr, "web console listening");
            }
            for (addr, reason) in &server.failed {
                tracing::warn!(%addr, %reason, "web console cannot listen");
            }
            self.server = Some(server);
        }
        self.plan = plan;
        Ok(())
    }
}

/// The addresses of the chosen cards; none are looked up when none are chosen.
fn adapters(settings: &WebSettings) -> Vec<NetworkInterfaceInfo> {
    if settings.adapters.is_empty() {
        Vec::new()
    } else {
        proxyfilter_engine::try_list_system_interfaces().unwrap_or_default()
    }
}

impl WebControl {
    pub(crate) fn settings(&self) -> WebSettings {
        self.state.lock().settings.clone()
    }

    #[cfg(any(feature = "console", test))]
    pub(crate) fn status(&self) -> WebStatus {
        self.state.lock().status()
    }

    #[cfg(any(feature = "console", test))]
    /// Store `settings` and listen as they say. Nothing changes if they
    /// cannot be read or written.
    pub(crate) fn apply(
        &self,
        data_dir: &Path,
        mut settings: WebSettings,
        api: Arc<dyn Api>,
    ) -> Result<WebStatus, WebError> {
        settings = kept(settings);
        settings.entry = settings::parse_entry(&settings.entry).map_err(WebError::Invalid)?;
        let plan = settings::plan(&settings, &adapters(&settings)).map_err(WebError::Invalid)?;
        let keep_token = !settings.token.is_empty();
        let mut state = self.state.lock();
        // The page never sees the password's hash: only `set_password` changes
        // it. Nor does every page see the token, which can only be renewed.
        // Merge secrets under `state` after `adapters()`/`plan()` finish so a
        // concurrent `set_password` cannot be overwritten by a stale snapshot.
        let saved = settings::load(data_dir).unwrap_or_else(|_| state.settings.clone());
        settings.password = saved.password;
        if keep_token {
            settings.token = saved.token;
        }
        if settings.enabled {
            settings::complete(&mut settings)
                .map_err(|error| WebError::Start(error.to_string()))?;
        }
        settings::save(data_dir, &settings).map_err(|error| WebError::Save(error.to_string()))?;
        state.settings = settings;
        state.open(plan, &self.sessions, &self.closed, api)?;
        Ok(state.status())
    }

    #[cfg(any(feature = "console", test))]
    /// Choose the password for signing in from other devices; empty removes it.
    /// `current` is asked of a browser that is not on this computer.
    pub(crate) fn set_password(
        &self,
        data_dir: &Path,
        current: Option<&str>,
        new: &str,
    ) -> Result<WebStatus, WebError> {
        if let Some(current) = current {
            let from = std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED);
            self.sessions
                .check_password(from, current, Instant::now())
                .map_err(|_| WebError::Invalid(settings::Invalid::CurrentPassword))?;
        }
        let hash = settings::hash_password(new).map_err(|invalid| match invalid {
            Some(invalid) => WebError::Invalid(invalid),
            None => WebError::Save("password hash".into()),
        })?;
        let mut state = self.state.lock();
        // Only the password is changed here; anything else another process
        // saved is still noticed and applied by the file watcher.
        let mut saved = settings::load(data_dir).unwrap_or_else(|_| state.settings.clone());
        saved.password = hash.clone();
        settings::save(data_dir, &saved).map_err(|error| WebError::Save(error.to_string()))?;
        state.settings.password = hash;
        self.sessions.set_access(access(&state.settings));
        Ok(state.status())
    }

    /// Open the console as last saved. A file that cannot be read leaves it off.
    pub(crate) fn restore(&self, data_dir: &Path, api: Arc<dyn Api>) -> Result<(), WebError> {
        let mut settings =
            kept(settings::load(data_dir).map_err(|error| WebError::Save(error.to_string()))?);
        // A console that is on always has an entry path, also one saved
        // before there were entry paths.
        if settings.enabled
            && settings::complete(&mut settings)
                .map_err(|error| WebError::Start(error.to_string()))?
        {
            settings::save(data_dir, &settings)
                .map_err(|error| WebError::Save(error.to_string()))?;
        }
        let plan = settings::plan(&settings, &adapters(&settings)).map_err(WebError::Invalid)?;
        let mut state = self.state.lock();
        state.settings = settings;
        state.open(plan, &self.sessions, &self.closed, api)
    }

    /// Follow a change another process saved.
    fn follow_file(&self, data_dir: &Path, api: impl FnOnce() -> Arc<dyn Api>) {
        let Ok(saved) = settings::load(data_dir) else {
            return;
        };
        let wanted = kept(saved);
        if wanted == self.settings() {
            return;
        }
        let refused = self.restore(data_dir, api()).is_err();
        let mut state = self.state.lock();
        if refused && state.refused.as_ref() != Some(&wanted) {
            tracing::warn!("web console settings could not be applied");
        }
        state.refused = refused.then_some(wanted);
    }

    /// Open what could not be opened before, once its address exists or its
    /// port is free. At the start of the computer both may still take a while.
    fn retry_failed(&self, api: impl FnOnce() -> Arc<dyn Api>) {
        let mut state = self.state.lock();
        // Reopening closes every connection, so first see that it helps.
        let works = state.server.as_ref().is_some_and(|server| {
            let free = |addr: std::net::SocketAddr| std::net::TcpListener::bind(addr).is_ok();
            server.failed.iter().any(|(addr, _)| free(*addr))
        });
        if works {
            let plan = state.plan.clone();
            let _ = state.open(plan, &self.sessions, &self.closed, api());
        }
    }

    /// Follow a chosen network card whose address changed.
    fn follow_adapters(&self, api: impl FnOnce() -> Arc<dyn Api>) {
        let settings = self.settings();
        if !settings.enabled || settings.adapters.is_empty() {
            return;
        }
        let Ok(plan) = settings::plan(&settings, &adapters(&settings)) else {
            return;
        };
        let mut state = self.state.lock();
        // Saved settings may have changed while the cards were listed.
        if state.settings == settings && state.plan != plan {
            let _ = state.open(plan, &self.sessions, &self.closed, api());
        }
    }

    /// Close every socket for good, on shutdown.
    pub(crate) fn stop(&self) {
        self.closed.store(true, Ordering::Release);
        let server = self.state.lock().server.take();
        drop(server);
    }
}

/// Calls from the browser, answered by the core for as long as it lives.
struct CoreApi {
    core: Weak<UnifiedCore>,
    since: Instant,
    #[cfg(feature = "console")]
    page: api::PageState,
}

impl Api for CoreApi {
    fn call(&self, method: &str, params: Value, local: bool) -> Option<Value> {
        let core = self.core.upgrade()?;
        #[cfg(not(feature = "console"))]
        let _ = local;
        match method {
            // The same fixed operations the command line has.
            "ipc" => {
                let request: Request = serde_json::from_value(params).ok()?;
                // Closing the program is not a thing a browser tab does.
                if request == Request::Shutdown {
                    return None;
                }
                let ignore: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
                let response =
                    crate::ipc::handle(&core, self.since, RunMode::Headless, &ignore, request);
                serde_json::to_value(response).ok()
            }
            #[cfg(feature = "console")]
            _ => api::answer(&core, &self.page, method, &params, local),
            #[cfg(not(feature = "console"))]
            _ => None,
        }
    }

    fn call_json(&self, method: &str, params: Value, local: bool) -> Option<String> {
        let core = self.core.upgrade()?;
        #[cfg(not(feature = "console"))]
        let _ = local;
        match method {
            "ipc" => {
                let request: Request = serde_json::from_value(params).ok()?;
                if request == Request::Shutdown {
                    return None;
                }
                let ignore: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
                let response =
                    crate::ipc::handle(&core, self.since, RunMode::Headless, &ignore, request);
                serde_json::to_string(&response).ok()
            }
            #[cfg(feature = "console")]
            _ => api::answer_json(&core, &self.page, method, &params, local),
            #[cfg(not(feature = "console"))]
            _ => None,
        }
    }
}

fn api(core: &Arc<UnifiedCore>) -> Arc<dyn Api> {
    Arc::new(CoreApi {
        core: Arc::downgrade(core),
        since: Instant::now(),
        #[cfg(feature = "console")]
        page: api::PageState::new(shared_folder(&core.data_dir)),
    })
}

/// Whether accounts with fewer rights than this process can write the folder
/// that holds the console's token.
#[cfg(feature = "console")]
fn shared_folder(data_dir: &Path) -> bool {
    proxyfilter_engine::is_process_elevated() && !crate::service::admin_only(data_dir)
}

/// Open the console of a starting process, if the user turned it on.
pub(crate) fn start(core: &Arc<UnifiedCore>) {
    if core.web.restore(&core.data_dir, api(core)).is_err() {
        tracing::warn!("web console settings could not be applied");
    }
    let weak = Arc::downgrade(core);
    // Ends on its own once the core is gone.
    let _ = std::thread::Builder::new()
        .name("proxyfilter-web-watch".into())
        .spawn(move || {
            for tick in 1u32.. {
                std::thread::sleep(FILE_CHECK);
                let Some(core) = weak.upgrade() else {
                    return;
                };
                if core.web.closed.load(Ordering::Acquire) {
                    return;
                }
                core.web.follow_file(&core.data_dir, || api(&core));
                core.web.retry_failed(|| api(&core));
                if tick % CARD_CHECK_EVERY == 0 {
                    core.web.follow_adapters(|| api(&core));
                }
            }
        });
}

#[cfg(feature = "console")]
impl UnifiedCore {
    pub(crate) fn web_settings(&self) -> WebSettings {
        self.web.settings()
    }

    pub(crate) fn web_status(&self) -> WebStatus {
        self.web.status()
    }

    /// Run on a background thread: listing cards and saving both wait for the system.
    pub(crate) fn save_web_settings(
        self: &Arc<Self>,
        settings: WebSettings,
    ) -> Result<WebStatus, WebError> {
        self.web.apply(&self.data_dir, settings, api(self))
    }

    /// Run on a background thread: hashing a password is slow on purpose.
    pub(crate) fn set_web_password(
        self: &Arc<Self>,
        current: Option<String>,
        new: String,
    ) -> Result<WebStatus, WebError> {
        let new = zeroize::Zeroizing::new(new);
        self.web
            .set_password(&self.data_dir, current.as_deref(), &new)
    }
}

/// A value made up at run time, so that the tests keep no password in the source.
#[cfg(test)]
pub(crate) fn made_up() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let part = || RandomState::new().build_hasher().finish().to_string();
    [part(), part()].concat()
}

#[cfg(test)]
mod tests {
    use super::*;
    use settings::Invalid;

    struct Nothing;

    impl Api for Nothing {
        fn call(&self, _: &str, _: Value, _: bool) -> Option<Value> {
            None
        }
    }

    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    #[test]
    fn turning_it_on_opens_the_port_and_off_frees_it() {
        let dir = std::env::temp_dir().join(format!("pf-web-control-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let port = free_port();
        let control = WebControl::default();
        let mut wanted = WebSettings {
            enabled: true,
            ports: port.to_string(),
            ..WebSettings::default()
        };
        let status = control
            .apply(&dir, wanted.clone(), Arc::new(Nothing))
            .unwrap();
        let entry = control.settings().entry;
        assert_eq!(
            entry.len(),
            16,
            "an entry path is made with the first start"
        );
        assert_eq!(
            status.local_url(),
            Some(format!("http://127.0.0.1:{port}/{entry}/"))
        );
        assert!(!status.exposed);
        let token = control.settings().token;
        assert_eq!(token.len(), 64, "a token is made with the first start");
        std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();

        // What cannot be read changes nothing.
        let mut broken = control.settings();
        broken.addresses = "nowhere".into();
        assert!(matches!(
            control.apply(&dir, broken, Arc::new(Nothing)),
            Err(WebError::Invalid(Invalid::Address(_)))
        ));
        std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();

        wanted = control.settings();
        wanted.enabled = false;
        let status = control.apply(&dir, wanted, Arc::new(Nothing)).unwrap();
        assert_eq!(status, WebStatus::default());
        std::net::TcpListener::bind(("127.0.0.1", port)).expect("the port is free again");
        assert_eq!(control.settings().token, token);

        let restored = WebControl::default();
        restored.restore(&dir, Arc::new(Nothing)).unwrap();
        assert_eq!(restored.settings(), control.settings());
        assert_eq!(restored.status(), WebStatus::default());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(any(feature = "desktop", feature = "web-shell"))]
    #[test]
    fn the_link_the_program_opens_reaches_the_browser_whole() {
        let link = local_link("http://127.0.0.1:8765/entry/", "token").unwrap();
        assert!(link.starts_with("http://127.0.0.1:8765/entry/#ticket:t1."));
        assert!(!link.contains(['=', ',', '"', ' ']), "{link}");
    }

    #[test]
    fn a_password_is_kept_when_other_settings_are_saved() {
        let (chosen, other, wrong) = (made_up(), made_up(), made_up());
        let dir = tempfile::tempdir().unwrap();
        let control = WebControl::default();
        let wanted = WebSettings {
            enabled: true,
            ports: free_port().to_string(),
            ..WebSettings::default()
        };
        control
            .apply(dir.path(), wanted, Arc::new(Nothing))
            .unwrap();
        assert!(matches!(
            control.set_password(dir.path(), None, &chosen[..5]),
            Err(WebError::Invalid(Invalid::Password))
        ));
        control.set_password(dir.path(), None, &chosen).unwrap();
        let hash = control.settings().password;
        assert!(hash.starts_with("argon2id$"));
        let file = std::fs::read_to_string(dir.path().join("web.json")).unwrap();
        assert!(!file.contains(&chosen));

        // The page sends back what it was given, which is not the hash.
        let token = control.settings().token;
        assert_eq!(control.settings().public(true).token, token);
        let mut from_page = control.settings().public(false);
        assert_eq!(from_page.password, "set");
        assert!(!from_page.token_known() && !from_page.token.contains(&token));
        from_page.entry = " /chosen-entry/ ".into();
        let status = control
            .apply(dir.path(), from_page, Arc::new(Nothing))
            .unwrap();
        assert_eq!(status.entry, "chosen-entry");
        assert_eq!(control.settings().password, hash);
        assert_eq!(control.settings().token, token);
        let mut renewed = control.settings().public(false);
        renewed.token.clear();
        control
            .apply(dir.path(), renewed, Arc::new(Nothing))
            .unwrap();
        assert_eq!(control.settings().token.len(), 64);
        assert_ne!(control.settings().token, token);

        // A browser elsewhere has to know the current password.
        assert!(matches!(
            control.set_password(dir.path(), Some(&wrong), &other),
            Err(WebError::Invalid(Invalid::CurrentPassword))
        ));
        control
            .set_password(dir.path(), Some(&chosen), &other)
            .unwrap();
        assert_ne!(control.settings().password, hash);
        let none = String::new();
        control.set_password(dir.path(), None, &none).unwrap();
        assert_eq!(control.settings().password, "");
        control.stop();
    }

    #[test]
    fn a_port_that_was_taken_is_opened_once_it_is_free() {
        let dir = tempfile::tempdir().unwrap();
        let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = taken.local_addr().unwrap().port();
        let control = WebControl::default();
        let wanted = WebSettings {
            enabled: true,
            ports: port.to_string(),
            ..WebSettings::default()
        };
        let status = control
            .apply(dir.path(), wanted, Arc::new(Nothing))
            .unwrap();
        assert_eq!((status.listening.len(), status.failed.len()), (0, 1));
        control.retry_failed(|| Arc::new(Nothing));
        assert_eq!(control.status(), status, "still taken");
        drop(taken);
        control.retry_failed(|| Arc::new(Nothing));
        let status = control.status();
        assert_eq!((status.listening.len(), status.failed.len()), (1, 0));
        control.stop();
    }

    #[test]
    fn a_console_saved_without_an_entry_gets_one_before_it_opens() {
        let dir = tempfile::tempdir().unwrap();
        let text = format!(
            r#"{{"enabled":true,"ports":"{}","token":"old"}}"#,
            free_port()
        );
        std::fs::write(dir.path().join("web.json"), text).unwrap();
        let control = WebControl::default();
        control.restore(dir.path(), Arc::new(Nothing)).unwrap();
        let entry = control.settings().entry;
        assert_eq!(entry.len(), 16);
        assert_eq!(settings::load(dir.path()).unwrap().entry, entry);
        control.stop();
    }

    #[test]
    fn concurrent_apply_preserves_password_set_in_parallel() {
        let dir = tempfile::tempdir().unwrap();
        let control = Arc::new(WebControl::default());
        let initial = WebSettings {
            enabled: true,
            ports: free_port().to_string(),
            ..WebSettings::default()
        };
        control
            .apply(dir.path(), initial, Arc::new(Nothing))
            .unwrap();

        let chosen = made_up();
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let mut updated = control.settings().public(false);
        updated.entry = "parallel-entry01".into();

        let c_pw = control.clone();
        let d_pw = dir.path().to_path_buf();
        let b_pw = barrier.clone();
        let chosen_pw = chosen.clone();
        let t_pw = std::thread::spawn(move || {
            b_pw.wait();
            c_pw.set_password(&d_pw, None, &chosen_pw).unwrap();
        });

        let c_apply = control.clone();
        let d_apply = dir.path().to_path_buf();
        let t_apply = std::thread::spawn(move || {
            barrier.wait();
            c_apply.apply(&d_apply, updated, Arc::new(Nothing)).unwrap();
        });

        t_pw.join().unwrap();
        t_apply.join().unwrap();

        let in_mem = control.settings().password;
        let on_disk = settings::load(dir.path()).unwrap().password;
        assert!(
            proxyfilter_core::password::verify_password(&chosen, &in_mem),
            "in-memory password lost: {in_mem}"
        );
        assert!(
            proxyfilter_core::password::verify_password(&chosen, &on_disk),
            "on-disk password lost: {on_disk}"
        );
        control.stop();
    }
}
