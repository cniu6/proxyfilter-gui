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

/// What a signed-in browser may ask. `None` is an unknown method.
pub(crate) trait Api: Send + Sync + 'static {
    /// `local` says the browser is on this computer.
    fn call(&self, method: &str, params: Value, local: bool) -> Option<Value>;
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
}

impl State {
    #[cfg(any(feature = "console", test))]
    fn status(&self) -> WebStatus {
        let Some(server) = &self.server else {
            return WebStatus::default();
        };
        WebStatus {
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
        // The old sockets have to be free before the same ones are bound.
        self.server = None;
        sessions.set_token(&self.settings.token);
        if self.settings.enabled && !closed.load(Ordering::Acquire) {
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
        let plan = settings::plan(&settings, &adapters(&settings)).map_err(WebError::Invalid)?;
        if settings.enabled && settings.token.is_empty() {
            settings.token =
                auth::random_secret().map_err(|error| WebError::Start(error.to_string()))?;
        }
        let mut state = self.state.lock();
        settings::save(data_dir, &settings).map_err(|error| WebError::Save(error.to_string()))?;
        state.settings = settings;
        state.open(plan, &self.sessions, &self.closed, api)?;
        Ok(state.status())
    }

    /// Open the console as last saved. A file that cannot be read leaves it off.
    pub(crate) fn restore(&self, data_dir: &Path, api: Arc<dyn Api>) -> Result<(), WebError> {
        let settings =
            kept(settings::load(data_dir).map_err(|error| WebError::Save(error.to_string()))?);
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
        if kept(saved) != self.settings() && self.restore(data_dir, api()).is_err() {
            tracing::warn!("web console settings could not be applied");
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
        assert_eq!(
            status.local_url(),
            Some(format!("http://127.0.0.1:{port}/"))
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
}
