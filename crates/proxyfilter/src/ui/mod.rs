//! GPUI owns unsaved forms. UnifiedCore remains the sole owner of applied settings.
pub(crate) mod accent;
pub(crate) mod app_icons;
mod app_names;
pub(crate) mod appearance;
pub(crate) mod assets;
mod chain_draft;
mod clipboard;
mod components;
mod controls;
pub(crate) mod d3d_guard;
mod fakeip_inputs;
mod fields;
mod gate;
mod idle;
mod lifecycle;
pub(crate) mod mode_icons;
mod node_draft;
mod palette;
pub(crate) mod prefs;
mod profiles_cache;
// Forwards to a background instance over the local control channel; the web
// console's page has no such channel.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod remote;
pub(crate) mod render_env;
mod rule_draft;
mod shell;
#[cfg(target_os = "linux")]
pub(crate) use shell::frame::claim_x11_frame;
#[cfg(target_os = "linux")]
pub(crate) use shell::frame::requested_decorations as frame_decorations;
mod search;
mod snapshot;
pub(crate) mod startup_error;
mod table_prefs;
mod theme_tokens;
pub(crate) mod tokens;
mod typography;
pub(crate) mod unlock;
mod updates;
mod views;
mod welcome;
mod widgets;
pub(crate) mod window_open;
pub(crate) mod zoom;

use crate::core::{AppCommand, CommandState};
#[cfg(target_arch = "wasm32")]
pub(in crate::ui) type UiCore = crate::core::UnifiedCore;
#[cfg(not(target_arch = "wasm32"))]
pub(in crate::ui) type UiCore = crate::gui_bridge::client::UiCore;
use crate::{
    i18n::{common, desk as desk_tr, settings as settings_tr},
    problem::Problem,
};
use chain_draft::ChainDraft;
use fields::Field;
use gate::{Frame, Gate};
use gpui_kit::component::{input::InputEvent, slider::SliderState, theme::ActiveTheme};
use gpui_kit::*;
use node_draft::{GroupDraft, NodeDraft};
use proxyfilter_core::{
    AppConfig, EngineMode, MemLogCategory, NetworkInterfaceInfo, TelemetrySnapshot,
};
use proxyfilter_engine::{probe_host, EngineDescriptor, HostEnvironment};
use rule_draft::RuleDraft;
use shell::NavTab;
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use views::rules::TestFlow;

static ANIMATIONS_ENABLED: AtomicBool = AtomicBool::new(true);

pub(crate) fn animations_enabled() -> bool {
    ANIMATIONS_ENABLED.load(Ordering::Relaxed)
        && !render_env::low_overhead()
        && !render_env::system_reduce_motion()
}

/// The setting alone, for the light transitions of switching; see
/// `widgets::motion`.
pub(crate) fn animations_switched_on() -> bool {
    ANIMATIONS_ENABLED.load(Ordering::Relaxed)
}

pub(crate) fn sync_animations(enabled: bool) {
    ANIMATIONS_ENABLED.store(enabled, Ordering::Relaxed);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum SettingsTab {
    #[default]
    General,
    Logs,
    About,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolTab {
    Sockets,
    Wifi,
    Ip,
    Dns,
    PortCheck,
    StartupScripts,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProtoFilter {
    All,
    Tcp,
    Udp,
    Quic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RuleFilter {
    All,
    Proxy,
    Direct,
    DirectNic,
    Block,
    Enabled,
    Disabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProxyKindFilter {
    All,
    Groups,
    Chains,
    Nodes,
}

#[derive(Clone, PartialEq, Eq)]
enum Confirm {
    DeleteNode(String),
    DeleteGroup(String),
    DeleteChain(String),
    DeleteRule(String),
    DeleteProfile(String),
    DeleteStartupScript(String),
    DiscardRule,
    DiscardNode,
    DiscardGroup,
    DiscardChain,
    DiscardTun,
    DiscardBatchIo,
    DiscardProfile(Option<views::profiles::modal::ModalTarget>),
    ClearLogs,
    ExportPlaintextFile,
    CopyPlaintextToml,
    CopyPlaintextBatch(views::batch_io::BatchIoKind),
    SavePlaintextBatch(views::batch_io::BatchIoKind),
    ExportBundle,
    ImportBundle,
    Engine(views::engines::Review),
    Elevate(crate::elevation::ElevationModal),
    InstallDependencies(views::engines::InstallRequest),
    /// Download the signed Windows drivers.
    InstallDrivers,
    /// Follow the install held in `install_console`.
    InstallConsole,
    /// The NDIS mode was picked and its driver is not installed yet.
    InstallNdis,
    /// Why Windows may refuse a driver, and what can be done here.
    DriverPolicy(proxyfilter_engine::driver_policy::DriverBlocks),
    /// Memory integrity was just changed and takes effect after a restart.
    RestartWindows {
        memory_integrity_on: bool,
    },
    /// Force-terminate a process from the Connections page after confirmation.
    StopProcess {
        pid: u32,
        name: String,
        path: String,
    },
    /// Terminate and relaunch an executable from the Connections page.
    RestartProcess {
        pid: u32,
        name: String,
        path: String,
    },
}

pub(crate) fn initial_prefs(core: &UiCore) -> prefs::UiPrefs {
    prefs::UiPrefs::load(&core.data_dir)
}

/// Modes that listen on the loopback address, so apps (or OS system proxy) connect to it.
/// Transparent modes (TUN, WinDivert, WFP, DirectNIC) open no local proxy port.
pub(crate) fn opens_port(mode: EngineMode) -> bool {
    matches!(mode, EngineMode::MixedInbound)
}

fn mode_label(mode: EngineMode) -> &'static str {
    mode.short_name()
}

/// The primary engine and what runs beside it, e.g. "TUN + Mixed".
fn stack_label(cfg: &AppConfig) -> String {
    // The stacked port is shown by its address, not as another name.
    std::iter::once(cfg.active_engine)
        .chain(
            cfg.companions()
                .into_iter()
                .filter(|mode| *mode != EngineMode::MixedInbound),
        )
        .map(mode_label)
        .collect::<Vec<_>>()
        .join(" + ")
}

/// The main Mixed address belongs to the current selection.
fn serves_main_port(cfg: &AppConfig) -> bool {
    opens_port(cfg.active_engine) || cfg.companions().contains(&EngineMode::MixedInbound)
}

/// Distance from the click to the farthest viewport corner.
fn ripple_radius(origin: Point<Pixels>, size: Size<Pixels>) -> f32 {
    let x = f32::from(origin.x).clamp(0., f32::from(size.width));
    let y = f32::from(origin.y).clamp(0., f32::from(size.height));
    let width = f32::from(size.width);
    let height = f32::from(size.height);
    let dx = x.max(width - x);
    let dy = y.max(height - y);
    (dx * dx + dy * dy).sqrt()
}

/// One in-flight theme change. The interface already shows the new theme; the
/// snapshot of the old look covers everything outside a circle that grows from
/// the click point, so the circle edge is the only place the two themes meet.
struct Ripple {
    epoch: u64,
    origin: Point<Pixels>,
    max_radius: f32,
    snapshot: Arc<RenderImage>,
}

/// Connections read each time, live ones first. More than a screenful, so
/// grouping, sorting and searching see what is there; the store keeps 2048.
const CONNECTIONS_READ: usize = 1000;

/// Window-local drafts survive sampling, resizing, navigation and failed saves.
pub struct ProxyFilterApp {
    core: Arc<UiCore>,
    gate: Gate,
    active_tab: NavTab,
    page_epoch: u64,
    page_direction: f32,
    nav_bounds: std::rc::Rc<std::cell::RefCell<shell::NavBounds>>,
    sparkline_hover: Option<usize>,
    sparkline_bounds: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    /// Overview rate chart: the sample under the pointer and where it drew.
    rate_hover: Option<usize>,
    /// The overview's "other apps" is opened.
    overview_others_open: bool,
    /// Hovered KPI cell and sample of the figure band.
    band_hover: Option<(usize, usize)>,
    band_bounds: [std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>; 4],
    rate_bounds: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    page_scrolls: shell::PageScrolls,
    /// Window-wide view choices; see `shell::desk`.
    desk: shell::Desk,
    /// Width the page body has this frame, for tables that drop columns.
    content_w: Pixels,
    compact: bool,
    /// Window shorter than the dense pages need when their controls wrap.
    short: bool,
    /// Window too short for the sidebar's traffic chart and every nav item.
    cramped: bool,
    nav_icon_only: bool,
    wide: bool,
    snapshot: TelemetrySnapshot,
    interfaces: Option<Vec<NetworkInterfaceInfo>>,
    web_form: views::settings::WebForm,
    descriptors: Vec<EngineDescriptor>,
    host_env: HostEnvironment,
    engine_readiness: HashMap<EngineMode, proxyfilter_engine::EngineReadiness>,
    missing_deps: Vec<proxyfilter_engine::Dependency>,
    dns_stats: Option<proxyfilter_engine::dns::DnsStats>,
    proto_filter: ProtoFilter,
    tool_tab: ToolTab,
    quick_tools: views::tools::State,
    startup_scripts: views::startup_scripts::State,
    port_lookup: views::port_lookup::State,
    ip_info: views::ip_info::State,
    wifi: views::wifi::State,
    ports: views::ports::State,
    /// Strict mode was switched on and waits for the second press.
    strict_confirm: bool,
    node_batch: views::proxies::BatchState,
    rule_batch: views::rules::BatchState,
    conn_batch: views::connections::BatchState,
    system_port_pending: bool,
    conn_scroll: UniformListScrollHandle,
    conn_state_filter: views::connections::ConnStateFilter,
    conn_sort: views::connections::ConnSort,
    conn_sort_desc: bool,
    /// Live speeds for the overview topology, measured between renders.
    topology_rates: std::cell::RefCell<views::overview::topology::rates::Rates>,
    /// Every proxy, group and chain name seen this run, so records from a
    /// profile that was switched away still show names, not internal ids.
    seen_proxy_names: std::cell::RefCell<views::connections::display::ProxyNames>,
    /// What the list shows while rows are ticked or its menu is open, so they
    /// neither move nor vanish.
    conn_frozen: Option<TelemetrySnapshot>,
    conn_view: views::connections::View,
    pub(in crate::ui) rules_hovered: bool,
    pub(in crate::ui) rules_frozen_hits: Option<(HashMap<String, u64>, u64)>,
    pub(in crate::ui) proxies_hovered: bool,
    pub(in crate::ui) proxies_frozen_bytes: Option<HashMap<String, u64>>,
    conn_search: Field,
    _conn_search_sub: Subscription,
    /// The open node dropdown, if any.
    upstream_menu: Option<widgets::upstream_picker::Menu>,
    /// The way back from visits to the node page.
    returns: Vec<shell::returns::Origin>,
    /// The entry a visit to the node page points out.
    proxy_spot: Option<String>,
    proxy_search: Field,
    /// Text of `proxy_search`, for code that has no app context.
    proxy_terms: String,
    _proxy_search_sub: Subscription,
    proxy_filter: ProxyKindFilter,
    rule_filter: RuleFilter,
    rule_group_filter: Option<String>,
    rule_screen: views::rules::Screen,
    profiles_cache: profiles_cache::ProfilesCache,
    profile_form: Option<views::profiles::ProfileForm>,
    profile_modal: Option<views::profiles::ProfileModalState>,
    batch_io: Option<views::batch_io::BatchIoModal>,
    /// A whole-setup file waiting for the user's confirmation.
    pending_bundle: Option<Box<proxyfilter_core::ConfigBundle>>,
    bundle_pending: bool,
    profile_order: Vec<String>,
    proc_modal: Option<views::rules::proc_modal::ProcModalState>,
    /// Numbers picker dialogs and window drags, so late results are dropped.
    proc_modal_epoch: u64,
    /// Proxy cores seen by the last process read, offered by the templates.
    detected_cores: Vec<String>,
    profile_name: Field,
    proxy_scroll: UniformListScrollHandle,
    rule: Option<RuleDraft>,
    node: Option<NodeDraft>,
    /// Set while the latency test address is being edited.
    latency_url: Option<Field>,
    group: Option<GroupDraft>,
    chain: Option<ChainDraft>,
    tester: TestFlow,
    listener: Field,
    listener_failure: Option<Problem>,
    tun_modal: Option<views::engines::TunModalState>,
    exempt_procs_input: Field,
    fakeip_inputs: fakeip_inputs::FakeIpInputs,
    confirm: Option<Confirm>,
    encryption_modal: Option<views::settings::EncryptionModal>,
    toasts: Vec<shell::ToastItem>,
    toast_seq: u64,
    toast_clock_running: bool,
    preferences_pending: bool,
    clear_pending: bool,
    profiles_pending: bool,
    interfaces_pending: bool,
    interfaces_epoch: u64,
    theme: prefs::ThemeChoice,
    accent: prefs::AccentChoice,
    backdrop: prefs::BackdropChoice,
    animations: bool,
    close_to_tray: bool,
    always_on_top: bool,
    /// Top-row press armed for a window move (macOS and the Linux client
    /// frame, where the app owns title dragging).
    title_drag: bool,
    ui_scale: u16,
    scale_slider: Entity<SliderState>,
    _scale_slider_sub: Subscription,
    /// Last normal window frame, written back to `ui_prefs.toml` at most once
    /// per couple of seconds while the user resizes or moves the window.
    window_geometry: Option<prefs::WindowGeometry>,
    last_geometry_write: web_time::Instant,
    ripple_epoch: u64,
    ripple: Option<Ripple>,
    onboarded: bool,
    overlay_focus: FocusHandle,
    overlay_return: Option<FocusHandle>,
    overlay_open: bool,
    trim_memory: bool,
    /// Linux: the window manager draws the frame instead of the app.
    system_frame: bool,
    /// Last read of the sign-in entry and Windows service; refreshed when Settings opens.
    autostart: bool,
    service_state: crate::service::ServiceState,
    service_pending: bool,
    elevated: bool,
    drivers_downloading: bool,
    deps_installing: bool,
    ndis_installing: bool,
    /// The last engine start was refused because of its driver.
    driver_refused: bool,
    /// Memory integrity is off because this program turned it off.
    hvci_restorable: bool,
    install_console: Option<views::engines::console::InstallConsole>,
    elevation_epoch: u64,
    hidden_in_tray: bool,
    /// The window is minimized, as last seen by its one-second loop.
    minimized: bool,
    exiting: bool,
    custom_locale: Option<String>,
    crash_log_count: usize,
    pending_crash_scan: bool,
    pending_interfaces_load: bool,
    pending_service_refresh: bool,
    settings_tab: SettingsTab,
    settings_page: views::settings::Screen,
    /// The license summary on the About page is unfolded.
    license_open: bool,
    notices: Option<views::settings::NoticesDialog>,
    updates: updates::Updates,
    update_proxy: Field,
    #[cfg(not(target_arch = "wasm32"))]
    rule_data: views::settings::RuleDataForm,
    mem_log_search: Field,
    _mem_log_search_sub: Subscription,
    mem_log_category: Option<MemLogCategory>,
    mem_log_level: Option<proxyfilter_core::MemLogLevel>,
    mem_log_grouped: bool,
    mem_log_group_key: Option<String>,
    mem_log_app_filter: Option<String>,
    mem_log_scroll: UniformListScrollHandle,
    log_pick: views::settings::logs::LogPick,
    last_tray_status: Option<crate::tray::TrayStatus>,
    tray: Option<crate::tray::TrayHandle>,
    _appearance_observer: Option<Subscription>,
    _activation_observer: Option<Subscription>,
    _keys: Option<Subscription>,
    /// Last desktop-portal appearance generation the palette was built from.
    #[cfg(target_os = "linux")]
    portal_generation: u64,
}

/// Keeps the application content alive while its window is hidden in the tray.
/// The window is destroyed (Wayland has no unminimize, and elsewhere its memory
/// goes back to the system) and the same entity is mounted in a fresh one.
#[derive(Default)]
pub(crate) struct MainWindowState {
    pub(crate) entity: Option<Entity<ProxyFilterApp>>,
    pub(crate) hidden_window: bool,
    /// Where the destroyed window was, so the next one opens there.
    placement: Option<(WindowBounds, Option<DisplayId>)>,
    lifecycle: idle::TrayWindowLifecycle<GraphicalEnvironment>,
}

impl MainWindowState {
    pub(super) fn on_window_destroy(&mut self, placement: (WindowBounds, Option<DisplayId>)) {
        self.placement = Some(placement);
        self.lifecycle.on_destroy();
        self.sync_hidden_flag();
    }

    pub(super) fn set_hidden_in_tray(&mut self, hidden: bool) {
        self.lifecycle.hidden_window = hidden;
        self.sync_hidden_flag();
    }

    pub(super) fn sync_hidden_flag(&mut self) {
        self.hidden_window = self.lifecycle.hidden_window;
    }
}

impl Global for MainWindowState {}

/// Effective web polling spec `(interval_secs, want_connections)`. Returns
/// `None` while paused, busy, hidden, or unmounted.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) fn poll_spec(cx: &App) -> Option<(u8, bool)> {
    let entity = cx.try_global::<MainWindowState>()?.entity.as_ref()?;
    let app = entity.read(cx);
    if app.hidden_in_tray || app.minimized || app.desk.paused || app.busy().is_some() {
        return None;
    }
    let want_connections =
        matches!(app.active_tab, NavTab::Connections) || app.proc_modal.is_some();
    Some((app.desk.refresh_secs.max(1), want_connections))
}

/// Apply the latest mirrored telemetry once per poll cycle so the web console
/// performs a single redraw instead of two racing 1 Hz timers.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) fn on_mirror_updated(cx: &mut App) {
    let Some(entity) = cx
        .try_global::<MainWindowState>()
        .and_then(|s| s.entity.clone())
    else {
        return;
    };
    entity.update(cx, |app, cx| {
        if app.hidden_in_tray || app.minimized || app.busy().is_some() {
            return;
        }
        app.take_snapshot();
        if app.active_tab == NavTab::Connections {
            app.retain_connections(cx);
        }
        cx.notify();
    });
}

fn probe_readiness(
    descriptors: &[EngineDescriptor],
    active: EngineMode,
    env: &HostEnvironment,
) -> HashMap<EngineMode, proxyfilter_engine::EngineReadiness> {
    descriptors
        .iter()
        .filter(|desc| views::engines::offered_here(desc.mode) || desc.mode == active)
        .map(|desc| (desc.mode, proxyfilter_engine::assess_engine(desc.mode, env)))
        .collect()
}

/// Reopen the tray-hidden window around the preserved application entity.
/// This keeps unsaved drafts and scroll state.
pub(crate) fn reopen_main_window(
    entity: Entity<ProxyFilterApp>,
    activation_token: Option<String>,
    cx: &mut App,
) {
    let has_live_env = cx.graphical_environment().is_some();
    let step = {
        let state = cx.default_global::<MainWindowState>();
        state.entity = Some(entity.clone());
        let step = state
            .lifecycle
            .begin_reopen(activation_token.clone(), has_live_env);
        state.sync_hidden_flag();
        step
    };
    let Some(maybe_environment) = step else {
        return;
    };
    // The graphics device was given back while hidden; connect again first.
    let Some(environment) = maybe_environment else {
        return open_hidden_window(entity, activation_token, cx);
    };
    let attach = cx.request_windowing(WindowingRequest::Windowed(environment.clone()));
    cx.spawn(async move |cx| {
        let attached = attach.await;
        cx.update(|cx| match attached {
            Ok(()) => open_hidden_window(entity, activation_token, cx),
            // Keep the connection to retry on the next tray click.
            Err(_) => {
                let state = cx.default_global::<MainWindowState>();
                state.lifecycle.on_reattach_failed(environment);
                state.sync_hidden_flag();
            }
        });
    })
    .detach();
}

fn open_hidden_window(
    entity: Entity<ProxyFilterApp>,
    activation_token: Option<String>,
    cx: &mut App,
) {
    let prefs = entity.read(cx).current_prefs();
    let mut options = crate::main_window_options(&prefs, cx);
    // Exactly where it was, maximized included.
    let placement = cx.default_global::<MainWindowState>().placement;
    if let Some((bounds, display)) = placement {
        options.window_bounds = Some(bounds);
        options.display_id = display.filter(|id| cx.find_display(*id).is_some());
    }
    let title = "ProxyFilterGUI";
    let content = entity.clone();
    let outcome_entity = entity.clone();
    let build = move |window: &mut Window, cx: &mut App| {
        let dark = appearance::apply(prefs.theme, Some(window), cx);
        appearance::apply_backdrop(window, prefs.backdrop, cx);
        appearance::frame(window, dark);
        appearance::apply_window_icon(window);
        appearance::always_on_top(window, prefs.always_on_top);
        zoom::apply(prefs.ui_scale, window, cx);
        window.set_window_title(title);
        #[cfg(target_os = "linux")]
        claim_x11_frame(window, prefs.system_frame);
        content.update(cx, |app, cx| {
            app.attach_window(window, cx);
            app.hidden_in_tray = false;
            app.refresh_localized_widgets(window, cx);
            crate::system::activate_window(window, activation_token.as_deref());
            #[cfg(target_os = "linux")]
            if let Some((bounds, _)) = placement {
                crate::system::restore_placement(window, bounds);
            }
            app.take_snapshot();
            cx.notify();
        });
        entity.clone()
    };
    window_open::open_then(options, cx, build, move |opened, cx| {
        let ok = opened.is_ok();
        let still_hidden = if ok {
            outcome_entity.read(cx).hidden_in_tray
        } else {
            outcome_entity.update(cx, |app, cx| {
                app.hidden_in_tray = true;
                cx.notify();
            });
            true
        };
        let state = cx.default_global::<MainWindowState>();
        state.lifecycle.finish_window_open(ok, still_hidden);
        state.sync_hidden_flag();
    });
}

impl ProxyFilterApp {
    /// Build the persistent input entities on the window's foreground thread.
    pub fn new(
        core: Arc<UiCore>,
        auto_activate: Option<crate::elevation::ElevationTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        palette::apply(cx);
        crate::i18n::reload_external(Some(&core.data_dir));
        let ui_prefs = prefs::UiPrefs::load(&core.data_dir);
        let custom_locale = if !ui_prefs.custom_locale.is_empty()
            && crate::i18n::activate_custom(&ui_prefs.custom_locale, Some(&core.data_dir))
        {
            Some(ui_prefs.custom_locale.clone())
        } else {
            None
        };
        let (addr, init_exempt_procs) = {
            let cfg = core.config.read();
            (
                cfg.mixed_listen_addr.clone(),
                cfg.dns_and_leak.exempt_process_names.join(", "),
            )
        };
        let web_form = views::settings::WebForm::new(&core.web_settings(), window, cx);
        let fakeip_inputs =
            fakeip_inputs::FakeIpInputs::new(&core.config.read().dns_and_leak.server, window, cx);
        // Startup touches many one-off pages; settle, then release them.
        let first_trim = ui_prefs.trim_memory;
        if first_trim {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(8)).await;
                let should_trim = this.update(cx, |app, _| app.trim_memory).unwrap_or(false);
                if should_trim {
                    cx.background_executor()
                        .spawn(async move { crate::system::trim_working_set() })
                        .await;
                }
            })
            .detach();
        }
        sync_animations(ui_prefs.animations);
        let mem_log_search = Field::new("", settings_tr::live_logs_search_placeholder, window, cx);
        let mem_log_search_entity = mem_log_search.entity();
        let _mem_log_search_sub =
            cx.subscribe(&mem_log_search_entity, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.log_pick.clear();
                    cx.notify();
                }
            });
        let conn_search = Field::new("", desk_tr::search_conns, window, cx);
        let conn_search_entity = conn_search.entity();
        let _conn_search_sub =
            cx.subscribe(&conn_search_entity, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.relist_connections(cx);
                    cx.notify();
                }
            });
        let proxy_search = Field::new("", desk_tr::search_proxies, window, cx);
        let _proxy_search_sub =
            cx.subscribe(&proxy_search.entity(), |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.proxy_terms = this.proxy_search.text(cx);
                    this.node_batch.retain_visible(&this.visible_ids());
                    this.proxy_scroll.scroll_to_item(0, ScrollStrategy::Top);
                    cx.notify();
                }
            });
        let desk = shell::Desk::new(&ui_prefs);
        let scale_slider = views::settings::scale_slider(ui_prefs.ui_scale, cx);
        let _scale_slider_sub = cx.subscribe_in(&scale_slider, window, Self::on_scale_slider);
        let (conn_sort, conn_sort_desc) = views::connections::ConnSort::saved(&ui_prefs.tables);
        let profile_order = views::profiles::model::load_order(&core.data_dir);
        let descriptors = core.engine_descriptors();
        let active_engine = core.config.read().active_engine;
        let host_env = probe_host(Some(&core.data_dir));
        let engine_readiness = probe_readiness(&descriptors, active_engine, &host_env);
        let missing_deps = proxyfilter_engine::missing_dependencies(&host_env);
        let startup_scripts = views::startup_scripts::State::new();
        let mut app = Self {
            snapshot: core.telemetry.snapshot(CONNECTIONS_READ),
            descriptors,
            host_env,
            engine_readiness,
            missing_deps,
            dns_stats: None,
            core,
            gate: Gate::default(),
            active_tab: NavTab::Overview,
            page_epoch: 0,
            page_direction: 1.0,
            nav_bounds: std::rc::Rc::new(std::cell::RefCell::new(shell::NavBounds::default())),
            sparkline_hover: None,
            sparkline_bounds: std::rc::Rc::new(std::cell::Cell::new(Bounds::default())),
            rate_hover: None,
            overview_others_open: false,
            band_hover: None,
            band_bounds: Default::default(),
            rate_bounds: std::rc::Rc::new(std::cell::Cell::new(Bounds::default())),
            page_scrolls: shell::PageScrolls::default(),
            desk,
            content_w: px(0.),
            compact: false,
            short: false,
            cramped: false,
            nav_icon_only: false,
            wide: false,
            interfaces: None,
            proto_filter: ProtoFilter::All,
            tool_tab: ToolTab::Sockets,
            quick_tools: views::tools::State::new(window, cx),
            startup_scripts,
            port_lookup: views::port_lookup::State::new(window, cx),
            wifi: views::wifi::State::new(window, cx),
            ip_info: views::ip_info::State::new(window, cx),
            ports: Default::default(),
            strict_confirm: false,
            node_batch: Default::default(),
            rule_batch: Default::default(),
            conn_batch: Default::default(),
            system_port_pending: false,
            conn_scroll: UniformListScrollHandle::new(),
            conn_state_filter: views::connections::ConnStateFilter::default(),
            conn_sort,
            conn_sort_desc,
            topology_rates: Default::default(),
            seen_proxy_names: Default::default(),
            conn_frozen: None,
            conn_view: views::connections::View::new(&ui_prefs),
            rules_hovered: false,
            rules_frozen_hits: None,
            proxies_hovered: false,
            proxies_frozen_bytes: None,
            conn_search,
            _conn_search_sub,
            upstream_menu: None,
            returns: Vec::new(),
            proxy_spot: None,
            proxy_search,
            proxy_terms: String::new(),
            _proxy_search_sub,
            proxy_filter: ProxyKindFilter::All,
            rule_filter: RuleFilter::All,
            rule_group_filter: None,
            rule_screen: views::rules::Screen::new(window, cx),
            profiles_cache: profiles_cache::ProfilesCache::default(),
            profile_form: None,
            profile_modal: None,
            batch_io: None,
            pending_bundle: None,
            bundle_pending: false,
            tun_modal: None,
            profile_order,
            proc_modal: None,
            proc_modal_epoch: 0,
            detected_cores: Vec::new(),
            profile_name: Field::new("", common::profile_placeholder, window, cx),
            proxy_scroll: UniformListScrollHandle::new(),
            rule: None,
            node: None,
            latency_url: None,
            group: None,
            chain: None,
            tester: TestFlow::new(window, cx),
            listener: Field::new_no_space(addr, common::listener_placeholder, window, cx),
            listener_failure: None,
            exempt_procs_input: Field::new(
                init_exempt_procs,
                crate::i18n::protection::exempt_procs_placeholder,
                window,
                cx,
            ),
            fakeip_inputs,
            web_form,
            confirm: None,
            encryption_modal: None,
            toasts: Vec::new(),
            toast_seq: 0,
            toast_clock_running: false,
            preferences_pending: false,
            clear_pending: false,
            profiles_pending: false,
            interfaces_pending: false,
            interfaces_epoch: 0,
            theme: ui_prefs.theme,
            accent: ui_prefs.accent,
            backdrop: ui_prefs.backdrop,
            animations: ui_prefs.animations,
            close_to_tray: ui_prefs.close_to_tray,
            always_on_top: ui_prefs.always_on_top,
            title_drag: false,
            ui_scale: ui_prefs.ui_scale,
            scale_slider,
            _scale_slider_sub,
            window_geometry: ui_prefs.window_geometry,
            last_geometry_write: web_time::Instant::now(),
            ripple_epoch: 0,
            ripple: None,
            onboarded: ui_prefs.onboarded,
            overlay_focus: cx.focus_handle().tab_stop(false),
            overlay_return: None,
            overlay_open: false,
            trim_memory: ui_prefs.trim_memory,
            system_frame: ui_prefs.system_frame,
            autostart: false,
            service_state: crate::service::ServiceState::Unknown,
            service_pending: false,
            elevated: crate::system::is_elevated(),
            drivers_downloading: false,
            deps_installing: false,
            ndis_installing: false,
            driver_refused: false,
            hvci_restorable: proxyfilter_engine::driver_policy::memory_integrity_turned_off_here(),
            install_console: None,
            elevation_epoch: 0,
            hidden_in_tray: false,
            minimized: false,
            exiting: false,
            custom_locale,
            crash_log_count: 0,
            pending_crash_scan: false,
            pending_interfaces_load: false,
            pending_service_refresh: true,
            settings_tab: SettingsTab::default(),
            settings_page: views::settings::Screen::new(window, cx),
            license_open: false,
            notices: None,
            updates: updates::Updates::default(),
            #[cfg(not(target_arch = "wasm32"))]
            rule_data: views::settings::RuleDataForm::new(window, cx),
            update_proxy: Field::new_no_space(
                "",
                crate::i18n::update::proxy_placeholder,
                window,
                cx,
            ),
            mem_log_search,
            _mem_log_search_sub,
            mem_log_category: None,
            mem_log_level: None,
            mem_log_grouped: false,
            mem_log_group_key: None,
            mem_log_app_filter: None,
            mem_log_scroll: UniformListScrollHandle::new(),
            log_pick: Default::default(),
            last_tray_status: None,
            tray: None,
            _appearance_observer: None,
            _activation_observer: None,
            _keys: None,
            #[cfg(target_os = "linux")]
            portal_generation: 0,
        };
        app._keys = Some(shell::keys::install(cx));
        app.attach_window(window, cx);
        app.spawn_background_ticks(cx);
        app.spawn_tray(window, cx);
        app.sync_tray_status();
        app.refresh_crash_logs(cx);
        app.refresh_startup_scripts_async(false, cx);
        app.warm_running_app_icons(cx);
        #[cfg(not(target_arch = "wasm32"))]
        if app.core.take_recovered_fault().is_some() {
            app.warn(crate::i18n::shell::tray_gui_recovered_notice());
        }
        if let Some(target) = auto_activate {
            app.run_post_elevation_target(target, window, cx);
        } else {
            #[cfg(all(
                any(windows, target_os = "linux", target_os = "macos"),
                feature = "desktop"
            ))]
            {
                let (auto_start, auto_elevate, active_mode) = {
                    let cfg = app.core.config.read();
                    (cfg.auto_start_listener, cfg.auto_elevate, cfg.active_engine)
                };
                if auto_start
                    && auto_elevate
                    && !app.elevated
                    && app.core.engine_status() == proxyfilter_engine::EngineStatus::Stopped
                    && app.engine_readiness(active_mode).level
                        == proxyfilter_engine::ReadinessLevel::NeedsElevation
                {
                    app.open_elevation_modal(
                        crate::elevation::ElevationTarget::StartActiveEngine,
                        cx,
                    );
                    app.start_elevation_flow(window, cx);
                }
            }
        }
        app
    }

    /// Pre-index running process paths off the UI thread so rule chips and
    /// connection rows show native executable icons immediately on startup.
    fn warm_running_app_icons(&self, cx: &mut Context<Self>) {
        #[cfg(target_arch = "wasm32")]
        {
            cx.spawn(async move |weak, cx| {
                let processes = proxyfilter_engine::list_running_processes_async().await;
                for proc_info in &processes {
                    app_icons::warm_name_index(&proc_info.name, &proc_info.path);
                }
                if !processes.is_empty() {
                    let _ = weak.update(cx, |_, cx| cx.notify());
                }
            })
            .detach();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let task = cx
                .background_executor()
                .spawn(async move { proxyfilter_engine::list_running_processes() });
            cx.spawn(async move |weak, cx| {
                let processes = task.await;
                for proc_info in &processes {
                    app_icons::warm_name_index(&proc_info.name, &proc_info.path);
                }
                if !processes.is_empty() {
                    let _ = weak.update(cx, |_, cx| cx.notify());
                }
            })
            .detach();
        }
    }

    /// Trim only if the window is still in the background after `delay`.
    fn schedule_trim(&self, delay: Duration, cx: &mut Context<Self>) {
        if !self.trim_memory {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let should_trim = this
                .update_in(cx, |app, window, _| {
                    app.trim_memory && !window.is_window_active()
                })
                .unwrap_or(false);
            if should_trim {
                cx.background_executor()
                    .spawn(async move { crate::system::trim_working_set() })
                    .await;
            }
        })
        .detach();
    }

    fn current_prefs(&self) -> prefs::UiPrefs {
        prefs::UiPrefs {
            theme: self.theme,
            accent: self.accent,
            backdrop: self.backdrop,
            animations: self.animations,
            close_to_tray: self.close_to_tray,
            always_on_top: self.always_on_top,
            ui_scale: self.ui_scale,
            onboarded: self.onboarded,
            trim_memory: self.trim_memory,
            custom_locale: self.custom_locale.clone().unwrap_or_default(),
            window_geometry: self.window_geometry,
            system_frame: self.system_frame,
            nav: self.desk.nav,
            band: self.desk.band,
            refresh_secs: self.desk.refresh_secs,
            details: self.desk.details,
            details_width: self.desk.details_width,
            conn_grouped: self.conn_view.grouped,
            hold_order: self.desk.hold_order,
            dialogs: self.desk.dialogs.clone(),
            tables: self.desk.tables.clone(),
        }
    }

    /// Capture the live window frame while it is neither maximized nor
    /// fullscreen, persisting at a gentle cadence so any exit path keeps the
    /// last layout.
    pub(super) fn track_window_geometry(&mut self, window: &Window) {
        // The browser owns its window frame and the server discards geometry from the page.
        #[cfg(target_arch = "wasm32")]
        {
            let _ = window;
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let WindowBounds::Windowed(bounds) = window.window_bounds() else {
                return;
            };
            let geometry = prefs::WindowGeometry {
                x: f32::from(bounds.origin.x).round() as i32,
                y: f32::from(bounds.origin.y).round() as i32,
                width: f32::from(bounds.size.width).round().max(0.) as u32,
                height: f32::from(bounds.size.height).round().max(0.) as u32,
            };
            if self.window_geometry == Some(geometry) {
                return;
            }
            self.window_geometry = Some(geometry);
            if self.last_geometry_write.elapsed() >= Duration::from_secs(2) {
                self.save_ui_prefs();
                self.last_geometry_write = web_time::Instant::now();
            }
        }
    }

    fn busy(&self) -> Option<CommandState> {
        let state = self.core.command_state();
        if state == CommandState::Closing {
            return Some(state);
        }
        if self.preferences_pending
            || self.clear_pending
            || self.profiles_pending
            || self.bundle_pending
        {
            return Some(CommandState::Applying);
        }
        self.gate.busy(state)
    }

    pub(in crate::ui) fn dismiss_confirm(&mut self) {
        if matches!(self.confirm, Some(Confirm::ImportBundle)) {
            self.pending_bundle = None;
        }
        self.confirm = None;
    }

    pub(in crate::ui) fn clear_hover_holds(&mut self) {
        self.rules_hovered = false;
        self.rules_frozen_hits = None;
        self.proxies_hovered = false;
        self.proxies_frozen_bytes = None;
        self.conn_view.hovered = false;
        self.sync_conn_hold();
        self.port_lookup.clear_hover();
    }

    /// What covers the page while something runs. A change that leaves the
    /// engines running keeps the page, so its lists do not blink or slide in
    /// again after every switch. Controls stay shut either way.
    fn page_cover(&self) -> Option<CommandState> {
        let state = self.busy()?;
        let whole = self.gate.swaps_engines() || self.bundle_pending || self.profiles_pending;
        (state != CommandState::Applying || whole).then_some(state)
    }

    fn frame(&self) -> Frame {
        self.gate.frame(self.core.config_revision())
    }

    /// Whether toolbars should drop the text of buttons that have an icon.
    fn small_toolbar(&self) -> bool {
        self.content_w < tokens::ICON_BUTTONS_BELOW
    }

    /// Check before reading a core lock or performing an external side effect.
    fn allows(&self, frame: Frame) -> bool {
        self.gate.allows(
            frame,
            self.core.command_state(),
            self.core.config_revision(),
        )
    }

    fn toggle_other_apps(&mut self, cx: &mut Context<Self>) {
        self.overview_others_open = !self.overview_others_open;
        cx.notify();
    }

    fn navigate(&mut self, next: NavTab) {
        if self.active_tab != next {
            match self.active_tab {
                NavTab::Ports => self.ports.leave(),
                NavTab::Proxies => {
                    self.node_batch.clear();
                    self.proxies_hovered = false;
                    self.proxies_frozen_bytes = None;
                }
                NavTab::Rules => {
                    self.rule_batch.clear();
                    self.rules_hovered = false;
                    self.rules_frozen_hits = None;
                }
                NavTab::Connections => {
                    self.conn_batch.clear();
                    self.conn_view.hovered = false;
                    self.sync_conn_hold();
                }
                NavTab::Tools => {
                    self.port_lookup.clear_hover();
                }
                NavTab::Settings => self.log_pick.clear(),
                _ => {}
            }
            self.forget_returns();
            self.gate.navigate();
            self.page_direction = if (next as usize) > (self.active_tab as usize) {
                1.0
            } else {
                -1.0
            };
            self.page_epoch = self.page_epoch.wrapping_add(1).max(1);
            self.active_tab = next;
            // A chart that leaves the screen under the pointer reports no exit.
            self.band_hover = None;
            self.rate_hover = None;
            // Discard picker metadata and invalidate any late enumeration.
            self.rule_screen.clear_pickers();
            self.interfaces = None;
            self.interfaces_pending = false;
            self.interfaces_epoch = self.interfaces_epoch.wrapping_add(1);
            self.dismiss_confirm();
            if self
                .encryption_modal
                .as_ref()
                .is_some_and(|modal| !modal.is_busy())
            {
                if let Some(mut modal) = self.encryption_modal.take() {
                    modal.clear_error();
                    drop(modal);
                }
            }
            if next == NavTab::Settings {
                self.pending_service_refresh = true;
                crate::i18n::reload_external(Some(&self.core.data_dir));
                self.pending_crash_scan = true;
            }
            #[cfg(not(target_arch = "wasm32"))]
            self.core.set_wants_connections(next == NavTab::Connections);
            if next == NavTab::Connections {
                self.core.request_poll();
            }
            if next == NavTab::Protection {
                self.refresh_dns_stats();
            }
            if matches!(next, NavTab::Rules | NavTab::Proxies) {
                self.pending_interfaces_load = true;
            }
            self.profile_form = None;
            if !self.profile_modal.as_ref().is_some_and(|m| m.busy) {
                self.profile_modal = None;
            }
            self.batch_io = None;
            self.proc_modal = None;
        }
    }

    fn message(&mut self, text: impl Into<SharedString>) {
        self.push_toast(shell::ToastKind::Info, text);
    }

    fn success(&mut self, text: impl Into<SharedString>) {
        self.push_toast(shell::ToastKind::Success, text);
    }

    fn warn(&mut self, text: impl Into<SharedString>) {
        self.push_toast(shell::ToastKind::Warning, text);
    }

    fn error(&mut self, text: impl Into<SharedString>) {
        let msg = crate::i18n::shell::operation_failed(text.into());
        self.push_toast(shell::ToastKind::Error, msg);
    }

    fn problem(&mut self, err: &anyhow::Error) {
        let problem = Problem::from_error(err);
        self.core.journal().report(problem);
        self.error(format!("{problem} · {}", problem.code()));
    }

    fn refresh_localized_widgets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(rule) = &self.rule {
            rule.refresh_language(window, cx);
        }
        if let Some(node) = &self.node {
            node.refresh_language(window, cx);
        }
        if let Some(group) = &self.group {
            group.refresh_language(window, cx);
        }
        if let Some(chain) = &self.chain {
            chain.refresh_language(window, cx);
        }
        self.tester.refresh_language(window, cx);
        if let Some(modal) = &self.proc_modal {
            modal.refresh_language(window, cx);
        }
        self.listener.refresh(window, cx);
        if let Some(m) = &self.tun_modal {
            m.refresh_placeholders(window, cx);
        }
        self.exempt_procs_input.refresh(window, cx);
        self.fakeip_inputs.refresh(window, cx);
        self.web_form.refresh(window, cx);
        self.ports.refresh(window, cx);
        self.wifi.refresh(window, cx);
        self.ip_info.refresh(window, cx);
        self.port_lookup.refresh(window, cx);
        self.quick_tools.refresh(window, cx);
        self.startup_scripts.refresh(window, cx);
        #[cfg(not(target_arch = "wasm32"))]
        self.rule_data.refresh(window, cx);
        self.update_proxy.refresh(window, cx);
        self.profile_name.refresh(window, cx);
        self.mem_log_search.refresh(window, cx);
        self.settings_page.refresh(window, cx);
        self.conn_search.refresh(window, cx);
        self.proxy_search.refresh(window, cx);
        self.rule_screen.refresh_language(window, cx);
        if let Some(menu) = &self.upstream_menu {
            menu.panel.refresh_language(window, cx);
        }
        self.sync_tray_labels();
        cx.refresh_windows();
    }

    fn activate_language(
        &mut self,
        language: proxyfilter_core::Language,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.custom_locale = None;
        self.save_ui_prefs();
        crate::i18n::activate(language);
        self.refresh_localized_widgets(window, cx);
    }

    fn save_custom_locale(&mut self, tag: &str, window: &mut Window, cx: &mut Context<Self>) {
        if crate::i18n::activate_custom(tag, Some(&self.core.data_dir)) {
            self.custom_locale = Some(tag.to_owned());
            self.save_ui_prefs();
            self.refresh_localized_widgets(window, cx);
            self.success(crate::i18n::settings::saved());
            cx.notify();
        }
    }

    fn refresh_crash_logs(&self, cx: &mut Context<Self>) {
        let logs_dir = self.core.data_dir.join("logs");
        let task = cx.background_executor().spawn(async move {
            let Ok(entries) = std::fs::read_dir(&logs_dir) else {
                return 0usize;
            };
            entries
                .filter_map(|e| e.ok())
                .filter(|e| {
                    let name = e.file_name();
                    let name = name.to_string_lossy();
                    name.starts_with("proxyfilter-panic-") && name.ends_with(".log")
                })
                .count()
        });
        cx.spawn(async move |weak, cx| {
            let count = task.await;
            let _ = weak.update(cx, |app, cx| {
                if app.crash_log_count != count {
                    app.crash_log_count = count;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Drop the reveal overlay and release its GPU texture.
    fn end_ripple(&mut self, window: &mut Window) {
        if let Some(ripple) = self.ripple.take() {
            let _ = window.drop_image(ripple.snapshot);
        }
    }

    /// Persist and animate a theme change without ever showing a flat fill.
    ///
    /// The pixels currently on screen are captured first, then the new theme is
    /// applied at once, so the live interface underneath is already final. The
    /// capture is painted over everything outside an accelerating circle that
    /// grows from the clicked switch; when the circle covers the window the
    /// overlay is removed, which changes no pixel. If the capture is not
    /// possible the theme is simply applied without animation.
    fn set_theme(
        &mut self,
        choice: prefs::ThemeChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if choice == self.theme {
            return;
        }
        let currently_dark = cx.theme().is_dark();
        let target_dark = appearance::is_dark(choice, Some(window), cx);
        self.theme = choice;
        self.ripple_epoch = self.ripple_epoch.wrapping_add(1).max(1);
        let epoch = self.ripple_epoch;

        // Persist asynchronously so disk I/O never stalls frame 0 of the ripple.
        let prefs_snapshot = self.current_prefs();
        let data_dir = self.core.data_dir.clone();
        let save_task = cx
            .background_executor()
            .spawn(async move { prefs_snapshot.save(&data_dir) });
        cx.spawn(async move |weak, cx| {
            if save_task.await.is_err() {
                let _ = weak.update(cx, |app, cx| {
                    app.warn(common::theme_not_saved());
                    cx.notify();
                });
            }
        })
        .detach();

        self.end_ripple(window);
        // Polarity unchanged (e.g. Dark -> Auto on a dark system): nothing to reveal.
        let animate = currently_dark != target_dark && animations_enabled() && !cx.reduce_motion();
        let origin = window.mouse_position();
        let max_radius = ripple_radius(origin, window.viewport_size());
        // Must happen before the theme changes: the screen still shows the old look.
        let snapshot = if animate {
            snapshot::capture(window)
        } else {
            None
        };
        let dark = appearance::apply(choice, Some(window), cx);
        appearance::frame(window, dark);
        let Some(snapshot) = snapshot else {
            cx.notify();
            return;
        };
        self.ripple = Some(Ripple {
            epoch,
            origin,
            max_radius,
            snapshot,
        });
        cx.notify();
        cx.spawn_in(window, async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(tokens::theme_ripple_hold_ms()))
                .await;
            let _ = weak.update_in(cx, |app, window, cx| {
                if app.ripple_epoch == epoch {
                    app.end_ripple(window);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn save_ui_prefs(&mut self) {
        if self.current_prefs().save(&self.core.data_dir).is_err() {
            self.warn(common::theme_not_saved());
        }
    }

    fn set_trim_memory(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.trim_memory = enabled;
        self.save_ui_prefs();
        if enabled {
            cx.background_executor()
                .spawn(async move { crate::system::trim_working_set() })
                .detach();
        }
    }

    pub(super) fn has_dirty_drafts(&self, cx: &App) -> bool {
        self.rule.as_ref().is_some_and(|d| d.is_dirty(cx))
            || self.node.as_ref().is_some_and(|d| d.is_dirty(cx))
            || self.group.as_ref().is_some_and(|d| d.is_dirty(cx))
            || self.chain.as_ref().is_some_and(|d| d.is_dirty(cx))
            || self.profile_modal.as_ref().is_some_and(|m| m.dirty)
            || self.batch_io.is_some()
            || self.pending_bundle.is_some()
            || self.startup_scripts.has_draft()
            || self.listener.text(cx) != self.core.config.read().mixed_listen_addr
    }

    fn finish_onboarding(&mut self) {
        self.onboarded = true;
        self.save_ui_prefs();
    }

    fn clear_logs(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.clear_pending || self.busy().is_some() {
            return;
        }
        self.clear_pending = true;
        self.gate.invalidate();
        let core = Arc::clone(&self.core);
        let task = cx
            .background_executor()
            .spawn(async move { core.clear_logs() });
        // Bind completion to the entity (not the window) so destroying the
        // window on Wayland tray hide never leaves `clear_pending` stuck true.
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |app, cx| {
                app.clear_pending = false;
                match result {
                    Ok(()) => {
                        app.crash_log_count = 0;
                        app.success(crate::i18n::settings::cleared());
                    }
                    Err(err) => app.problem(&err),
                }
                cx.refresh_windows();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn save_preferences(
        &mut self,
        preferences: proxyfilter_core::Preferences,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.preferences_pending || self.busy().is_some() {
            return;
        }
        let previous = self.core.preferences();
        if preferences == previous && self.custom_locale.is_none() {
            if preferences.language == proxyfilter_core::Language::System
                && self.active_tab == NavTab::Settings
            {
                self.activate_language(preferences.language, window, cx);
            }
            return;
        }
        self.preferences_pending = true;
        self.gate.invalidate();
        let window_handle = window.window_handle();
        let core = Arc::clone(&self.core);
        let task = cx
            .background_executor()
            .spawn(async move { core.save_preferences(preferences) });
        // Always finish on the entity so Wayland tray hide cannot leave `preferences_pending` stuck
        // or drop the active language update before emitting the saved toast.
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let mut succeeded = false;
            let _ = weak.update(cx, |app, cx| {
                app.preferences_pending = false;
                match result {
                    Ok(()) => {
                        succeeded = true;
                        app.custom_locale = None;
                        app.save_ui_prefs();
                        crate::i18n::activate(preferences.language);
                        app.success(crate::i18n::settings::saved());
                    }
                    Err(err) => app.problem(&err),
                }
                cx.refresh_windows();
                cx.notify();
            });
            if succeeded {
                let _ = window_handle.update(cx, |_, window, cx| {
                    let _ = weak.update(cx, |app, cx| {
                        app.refresh_localized_widgets(window, cx);
                    });
                });
            }
        })
        .detach();
        cx.notify();
    }

    // Release the read guard before queuing the runtime's background transaction.
    /// Turn an engine that runs beside the selected one on or off.
    pub(in crate::ui) fn set_stacked(
        &mut self,
        mode: EngineMode,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_config(
            crate::i18n::engines::saved(),
            window,
            cx,
            move |cfg| cfg.set_stacked(mode, on),
            |_, _, _| {},
        );
    }

    fn change_config(
        &mut self,
        success: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut AppConfig),
        on_done: impl FnOnce(&mut Self, bool, &mut Context<Self>) + 'static,
    ) {
        let frame = self.frame();
        if !self.allows(frame) {
            return;
        }
        let mut candidate = self.core.config.read().clone();
        edit(&mut candidate);
        self.apply_async(frame, candidate, success, window, cx, on_done);
    }

    /// Like `change_config`, but the edit may fail with a localized reason
    /// (e.g. reordering an unknown rule id); nothing is submitted on failure.
    fn try_config(
        &mut self,
        success: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut AppConfig) -> anyhow::Result<()>,
        on_done: impl FnOnce(&mut Self, bool, &mut Context<Self>) + 'static,
    ) {
        let frame = self.frame();
        if !self.allows(frame) {
            return;
        }
        let mut candidate = self.core.config.read().clone();
        if let Err(error) = edit(&mut candidate) {
            self.problem(&error);
            return;
        }
        self.apply_async(frame, candidate, success, window, cx, on_done);
    }

    pub(in crate::ui) fn select_group_member(
        &mut self,
        group_id: String,
        member_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let frame = self.frame();
        if !self.allows(frame) {
            return;
        }
        let mut cfg = self.core.config.read().clone();
        let Some(group) = cfg.proxy_groups.iter_mut().find(|g| g.id == group_id) else {
            return;
        };
        if group.selected_member.as_deref() == Some(member_id.as_str())
            || !group.members.contains(&member_id)
        {
            return;
        }
        group.selected_member = Some(member_id);
        self.apply_async(
            frame,
            cfg,
            crate::i18n::nodes::group_saved(),
            window,
            cx,
            |_, _, _| {},
        );
    }

    pub(in crate::ui) fn open_profile_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.confirm = None;
        views::profiles::ProfileModalState::open(self, window, cx);
    }

    pub(in crate::ui) fn open_proc_modal(
        &mut self,
        target: views::rules::proc_modal::ProcModalTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_program_picker(
            target,
            views::rules::proc_modal::Source::Running,
            Vec::new(),
            window,
            cx,
        );
    }

    /// Open the picker on one tab with some programs already ticked.
    pub(in crate::ui) fn open_program_picker(
        &mut self,
        target: views::rules::proc_modal::ProcModalTarget,
        source: views::rules::proc_modal::Source,
        programs: Vec<views::rules::proc_modal::Program>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.confirm = None;
        views::rules::proc_modal::ProcModalState::open(self, target, source, programs, window, cx);
        cx.notify();
    }

    /// An editor nobody changed is nothing to protect: close it ahead of a
    /// step that needs none open. Edited ones stay and block that step.
    pub(in crate::ui) fn drop_untouched_editors(&mut self, cx: &mut Context<Self>) {
        if self.rule.is_some() && !self.rule_holds_work(cx) {
            self.close_rule_editor();
        }
        if self.node.as_ref().is_some_and(|d| !d.is_dirty(cx)) {
            self.node = None;
            self.interfaces = None;
        }
        if self.group.as_ref().is_some_and(|d| !d.is_dirty(cx)) {
            self.group = None;
            self.interfaces = None;
        }
        if self.chain.as_ref().is_some_and(|d| !d.is_dirty(cx)) {
            self.chain = None;
        }
    }

    pub(in crate::ui) fn request_close_rule_editor(&mut self, cx: &mut Context<Self>) {
        let dirty = self.rule.as_ref().is_some_and(|d| d.is_dirty(cx));
        if dirty {
            self.confirm = Some(Confirm::DiscardRule);
        } else {
            self.close_rule_editor();
        }
        cx.notify();
    }

    pub(in crate::ui) fn request_close_node_editor(&mut self, cx: &mut Context<Self>) {
        let dirty = self.node.as_ref().is_some_and(|d| d.is_dirty(cx));
        if dirty {
            self.confirm = Some(Confirm::DiscardNode);
        } else {
            self.node = None;
            self.interfaces = None;
        }
        cx.notify();
    }

    pub(in crate::ui) fn request_close_group_editor(&mut self, cx: &mut Context<Self>) {
        let dirty = self.group.as_ref().is_some_and(|d| d.is_dirty(cx));
        if dirty {
            self.confirm = Some(Confirm::DiscardGroup);
        } else {
            self.group = None;
            self.interfaces = None;
        }
        cx.notify();
    }

    pub(in crate::ui) fn request_close_profile_modal(&mut self, cx: &mut Context<Self>) {
        if self.profile_modal.as_ref().is_some_and(|m| m.busy) {
            return;
        }
        let dirty = self.profile_modal.as_ref().is_some_and(|m| m.dirty);
        if dirty {
            self.confirm = Some(Confirm::DiscardProfile(None));
        } else {
            self.profile_modal = None;
            self.profile_form = None;
            self.dismiss_confirm();
        }
        cx.notify();
    }

    pub(in crate::ui) fn request_close_tun_modal(&mut self, cx: &mut Context<Self>) {
        let dirty = self.tun_modal.as_ref().is_some_and(|m| m.edited(cx));
        if dirty {
            self.confirm = Some(Confirm::DiscardTun);
        } else {
            self.tun_modal = None;
            self.dismiss_confirm();
        }
        cx.notify();
    }

    pub(in crate::ui) fn request_close_batch_io(&mut self, cx: &mut Context<Self>) {
        let dirty = self
            .batch_io
            .as_ref()
            .is_some_and(|m| !m.editor.read(cx).value().trim().is_empty());
        if dirty {
            self.confirm = Some(Confirm::DiscardBatchIo);
        } else {
            self.batch_io = None;
            self.dismiss_confirm();
        }
        cx.notify();
    }

    /// Read the newest sample unless the user paused refreshing or a change
    /// is being applied.
    pub(in crate::ui) fn take_snapshot(&mut self) {
        if self.desk.paused || self.busy().is_some() {
            return;
        }
        self.snapshot = self.core.telemetry.snapshot(CONNECTIONS_READ);
        self.conn_view
            .speeds
            .sample(web_time::Instant::now(), &self.snapshot.recent_connections);
        if self.active_tab == NavTab::Protection {
            self.refresh_dns_stats();
        }
    }

    pub(in crate::ui) fn refresh_host_env(&mut self) {
        let active = self.core.config.read().active_engine;
        self.host_env = probe_host(Some(&self.core.data_dir));
        self.elevated = self.host_env.is_elevated;
        self.engine_readiness = probe_readiness(&self.descriptors, active, &self.host_env);
        self.missing_deps = proxyfilter_engine::missing_dependencies(&self.host_env);
        self.hvci_restorable =
            proxyfilter_engine::driver_policy::memory_integrity_turned_off_here();
    }

    pub(in crate::ui) fn engine_readiness(
        &self,
        mode: EngineMode,
    ) -> proxyfilter_engine::EngineReadiness {
        self.engine_readiness
            .get(&mode)
            .cloned()
            .unwrap_or_else(|| proxyfilter_engine::EngineReadiness {
                mode,
                level: proxyfilter_engine::ReadinessLevel::UnsupportedOs,
                reason: String::new(),
                search_hint: None,
            })
    }

    fn refresh_dns_stats(&mut self) {
        #[cfg(target_arch = "wasm32")]
        {
            self.dns_stats = proxyfilter_engine::dns::current().map(|dns| dns.stats());
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.dns_stats = self.core.dns_stats();
        }
    }

    pub(in crate::ui) fn conn_hover_frozen(&self) -> bool {
        self.conn_view.hover_frozen(self.desk.hold_order)
    }

    pub(in crate::ui) fn hover_rules(&mut self, inside: bool) {
        self.rules_hovered = inside;
        if inside && self.desk.hold_order {
            if self.rules_frozen_hits.is_none() {
                self.rules_frozen_hits = Some((
                    self.core.rule_engine.hit_snapshot(),
                    self.core.rule_engine.default_hit_count(),
                ));
            }
        } else if !inside {
            self.rules_frozen_hits = None;
        }
    }

    pub(in crate::ui) fn hover_proxies(&mut self, inside: bool) {
        self.proxies_hovered = inside;
        if inside && self.desk.hold_order {
            if self.proxies_frozen_bytes.is_none() {
                self.proxies_frozen_bytes = Some(self.snapshot.per_proxy_bytes.clone());
            }
        } else if !inside {
            self.proxies_frozen_bytes = None;
        }
    }

    /// Ticked rows, an open row menu, or pointer hover (when enabled) freeze
    /// the list so rows do not move or vanish under the pointer; without any
    /// of them it is live again.
    pub(in crate::ui) fn sync_conn_hold(&mut self) {
        self.conn_view.sync_hold(
            self.desk.hold_order,
            self.conn_batch.is_empty(),
            &mut self.conn_frozen,
            &self.snapshot,
        );
    }

    /// A header click sorts by that column in its natural direction, a second
    /// click reverses it, and a third returns to the live snapshot order.
    pub(in crate::ui) fn set_conn_sort(&mut self, sort: views::connections::ConnSort) {
        use views::connections::ConnSort;
        if self.conn_sort != sort {
            self.conn_sort = sort;
            self.conn_sort_desc = sort.starts_descending();
        } else if sort != ConnSort::Default && self.conn_sort_desc == sort.starts_descending() {
            self.conn_sort_desc = !self.conn_sort_desc;
        } else {
            self.conn_sort = ConnSort::Default;
            self.conn_sort_desc = true;
        }
        self.save_conn_sort();
    }

    /// Sort from a column's menu: a direction, or `None` for the live order.
    pub(in crate::ui) fn sort_connections(
        &mut self,
        sort: views::connections::ConnSort,
        way: Option<bool>,
    ) {
        self.conn_sort = way.map_or(views::connections::ConnSort::Default, |_| sort);
        self.conn_sort_desc = way.unwrap_or(true);
        self.save_conn_sort();
    }

    fn save_conn_sort(&mut self) {
        self.conn_view.release_order();
        let sort = self.conn_sort.key().map(|key| (key, self.conn_sort_desc));
        self.desk
            .tables
            .set_sort(views::connections::table::KEY, sort);
        self.save_ui_prefs();
    }

    fn apply_async(
        &mut self,
        frame: Frame,
        cfg: AppConfig,
        success: &'static str,
        _window: &mut Window,
        cx: &mut Context<Self>,
        on_done: impl FnOnce(&mut Self, bool, &mut Context<Self>) + 'static,
    ) {
        let in_place = gate::engines_stay(&self.core.config.read(), &cfg);
        let submitted = self.gate.submit(
            frame,
            self.core.command_state(),
            self.core.config_revision(),
            AppCommand::Apply(Box::new(cfg)),
            |command, revision| self.core.try_submit(command, revision),
        );
        if in_place && matches!(submitted, Ok(Some(_))) {
            self.gate.keep_page();
        }
        let (id, task) = match submitted {
            Ok(Some(pair)) => pair,
            Ok(None) => return,
            Err(error) => {
                self.problem(&error);
                return;
            }
        };
        // Always complete `gate.finish` and `on_done` on the entity even if the
        // Wayland window was destroyed for tray hiding before the background transaction returned.
        cx.spawn(async move |weak, cx| {
            let outcome = task.await;
            let _ = weak.update(cx, |app, cx| {
                let Some(delivery) = app.gate.finish(
                    id,
                    app.core.command_state(),
                    app.core.config_revision(),
                    outcome,
                ) else {
                    return;
                };
                if delivery.changed {
                    app.confirm = None;
                    app.tester.result = None;
                }
                let ok = delivery.result.is_ok();
                match delivery.result {
                    Ok(()) if delivery.same_visit && !success.is_empty() => app.success(success),
                    Err(error) if delivery.same_visit => app.problem(&error),
                    Err(error) => {
                        let problem = Problem::from_error(&error);
                        app.core.journal().report(problem);
                    }
                    Ok(()) => {}
                }
                on_done(app, ok, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::ripple_radius;
    use gpui_kit::{point, px, size};

    #[test]
    fn ripple_radius_reaches_the_farthest_corner() {
        let origin = point(px(100.), px(50.));
        let viewport = size(px(1200.), px(800.));
        let dx: f32 = 1100.;
        let dy: f32 = 750.;
        let expected = (dx * dx + dy * dy).sqrt();
        assert!((ripple_radius(origin, viewport) - expected).abs() < 0.01);
    }

    #[test]
    fn ripple_radius_handles_edges_and_empty_viewports() {
        let viewport = size(px(200.), px(100.));
        // A click at the origin still covers the opposite corner.
        let corner = (200f32 * 200. + 100. * 100.).sqrt();
        assert!((ripple_radius(point(px(0.), px(0.)), viewport) - corner).abs() < 0.01);
        assert_eq!(
            ripple_radius(point(px(5.), px(5.)), size(px(0.), px(0.))),
            0.
        );
    }
}
