//! Remote control mode: a window that drives a background instance
//! (`--headless` / `--service`) through its control channel while that
//! instance keeps the data directory.

use super::boot_start::{service_step, BootStart};
use super::shell::frame::TitleDrag;
use super::startup_error::StartupErrorView;
use super::views::settings::ServiceOp;
use super::widgets::control::ControlExt;
use super::{palette, tokens, typography};
use crate::i18n::ipc as tr;
use crate::i18n::settings as settings_tr;
use crate::ipc::{self, Failure, CONTROL_TIMEOUT, QUERY_TIMEOUT};
use crate::service::ServiceState;
use crate::ui::widgets::prose::prose;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    scroll::ScrollableElement,
    switch::Switch,
    theme::ActiveTheme,
    v_flex, Disableable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::ipc::{
    EngineBrief, ListenerState, ProfileBrief, Reply, Request, RunMode, StatusReport,
};
use proxyfilter_core::MemoryLogEntry;
use std::path::PathBuf;
use std::time::Duration;

const POLL: Duration = Duration::from_secs(2);
const LOG_LINES: usize = 40;
const HIT_ROWS: usize = 12;

/// One poll of the background instance.
struct Snapshot {
    status: Result<StatusReport, String>,
    profiles: Vec<ProfileBrief>,
    active_profile: Option<String>,
    logs: Vec<MemoryLogEntry>,
    hits: Vec<(String, u64)>,
    default_hits: u64,
    sign_in: bool,
    service: ServiceState,
}

fn fetch(data_dir: &std::path::Path) -> Snapshot {
    let status = ipc::status(data_dir, QUERY_TIMEOUT).map_err(|failure: Failure| failure.code());
    let mut snapshot = Snapshot {
        status,
        profiles: Vec::new(),
        active_profile: None,
        logs: Vec::new(),
        hits: Vec::new(),
        default_hits: 0,
        sign_in: crate::system::autostart_enabled(),
        service: crate::service::query_status(),
    };
    if snapshot.status.is_err() {
        return snapshot;
    }
    if let Ok(Reply::Profiles { active, profiles }) =
        ipc::send(data_dir, &Request::ListProfiles, QUERY_TIMEOUT)
    {
        snapshot.active_profile = active;
        snapshot.profiles = profiles;
    }
    if let Ok(Reply::Logs { entries, .. }) = ipc::send(
        data_dir,
        &Request::LogTail { limit: LOG_LINES },
        QUERY_TIMEOUT,
    ) {
        snapshot.logs = entries;
    }
    if let Ok(Reply::RuleHits(report)) = ipc::send(data_dir, &Request::RuleHits, QUERY_TIMEOUT) {
        let mut hits: Vec<_> = report.hits.into_iter().filter(|(_, n)| *n > 0).collect();
        hits.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        hits.truncate(HIT_ROWS);
        snapshot.hits = hits;
        snapshot.default_hits = report.default_hits;
    }
    snapshot
}

/// Run on a background thread. The error is a diagnostic code.
fn open_console(data_dir: &std::path::Path) -> Result<(), &'static str> {
    let (link, turned_on) = crate::web::cli::sign_in_link(data_dir).map_err(|_| "PF1110")?;
    // The instance notices a newly opened console within a few seconds.
    if turned_on {
        std::thread::sleep(Duration::from_secs(4));
    }
    crate::system::open_local_url(&link).map_err(|_| "PF1107")
}

/// Run on a background thread. The error is a diagnostic code.
fn change_boot_start(
    data_dir: &std::path::Path,
    on: bool,
    step: Option<ServiceOp>,
) -> Result<(), &'static str> {
    let entry = || crate::system::set_autostart(on, data_dir).map_err(|_| "PF5301");
    let Some(op) = step else {
        return entry();
    };
    if crate::system::is_elevated() {
        entry()?;
        return match op {
            ServiceOp::Uninstall => crate::service::uninstall(),
            _ => crate::service::install_and_start(data_dir),
        }
        .map_err(|_| "PF5304");
    }
    // Windows asks for the rights; the entry follows only when that worked.
    #[cfg(windows)]
    {
        let flag = match op {
            ServiceOp::Uninstall => crate::service::UNINSTALL_FLAG,
            _ => crate::service::INSTALL_FLAG,
        };
        if !crate::elevation::run_service_command(flag, data_dir) {
            return Err("PF5304");
        }
        entry()
    }
    // Elsewhere the window shows the command to run for the service.
    #[cfg(not(windows))]
    entry()
}

fn format_uptime(secs: u64) -> String {
    format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
}

/// The window's content. Holds no profile and never touches the data directory.
pub(crate) struct RemoteView {
    data_dir: PathBuf,
    status: StatusReport,
    profiles: Vec<ProfileBrief>,
    active_profile: Option<String>,
    logs: Vec<MemoryLogEntry>,
    hits: Vec<(String, u64)>,
    default_hits: u64,
    /// Code of the failure that interrupted polling, if any.
    lost: Option<String>,
    /// `(success, text)` of the last command.
    message: Option<(bool, String)>,
    pending: bool,
    title_drag: bool,
    /// The sign-in entry and the boot service, as last read.
    sign_in: bool,
    service: ServiceState,
}

impl TitleDrag for RemoteView {
    fn title_drag(&mut self) -> &mut bool {
        &mut self.title_drag
    }
}

impl RemoteView {
    pub(crate) fn new(data_dir: PathBuf, status: StatusReport, cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |weak, cx| loop {
            let Ok(dir) = weak.update(cx, |this, _| this.data_dir.clone()) else {
                return;
            };
            let snapshot = cx
                .background_executor()
                .spawn(async move { fetch(&dir) })
                .await;
            if weak
                .update(cx, |this, cx| {
                    this.apply(snapshot);
                    cx.notify();
                })
                .is_err()
            {
                return;
            }
            cx.background_executor().timer(POLL).await;
        })
        .detach();
        Self {
            data_dir,
            status,
            profiles: Vec::new(),
            active_profile: None,
            logs: Vec::new(),
            hits: Vec::new(),
            default_hits: 0,
            lost: None,
            message: None,
            pending: false,
            title_drag: false,
            sign_in: crate::system::autostart_enabled(),
            service: crate::service::query_status(),
        }
    }

    fn apply(&mut self, snapshot: Snapshot) {
        self.sign_in = snapshot.sign_in;
        self.service = snapshot.service;
        match snapshot.status {
            Ok(status) => {
                self.status = status;
                self.lost = None;
                self.profiles = snapshot.profiles;
                self.active_profile = snapshot.active_profile;
                self.logs = snapshot.logs;
                self.hits = snapshot.hits;
                self.default_hits = snapshot.default_hits;
            }
            Err(code) => self.lost = Some(code),
        }
    }

    fn command(&mut self, request: Request, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        self.pending = true;
        self.message = None;
        let dir = self.data_dir.clone();
        let task = cx.background_executor().spawn(async move {
            ipc::send(&dir, &request, CONTROL_TIMEOUT)
                .map(|_| ())
                .map_err(|failure| failure.code())
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |this, cx| {
                this.pending = false;
                this.message = Some(match result {
                    Ok(()) => (true, tr::done().to_owned()),
                    Err(code) => (false, tr::failed_with(code)),
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Turn "start with the computer" on or off from the client: the entry is
    /// this account's, the service needs administrator rights.
    fn set_boot_start(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        let dir = self.data_dir.clone();
        let encrypted = proxyfilter_core::PersistenceStore::new(&dir)
            .is_encrypted()
            .unwrap_or(false);
        let step = service_step(on, self.service).filter(|_| !(on && encrypted));
        self.pending = true;
        self.message = None;
        let task = cx
            .background_executor()
            .spawn(async move { change_boot_start(&dir, on, step) });
        cx.spawn(async move |weak, cx| {
            let done = task.await;
            let _ = weak.update(cx, |this, cx| {
                this.pending = false;
                this.sign_in = crate::system::autostart_enabled();
                this.service = crate::service::query_status();
                this.message = Some(match done {
                    Ok(()) if step == Some(ServiceOp::Uninstall) => {
                        (true, tr::boot_removed().to_owned())
                    }
                    Ok(()) => (true, tr::done().to_owned()),
                    Err(code) => (false, tr::failed_with(code.to_owned())),
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The whole interface, in a browser, over the instance's web console.
    fn open_full_interface(&mut self, cx: &mut Context<Self>) {
        let dir = self.data_dir.clone();
        let task = cx
            .background_executor()
            .spawn(async move { open_console(&dir) });
        cx.spawn(async move |weak, cx| {
            if let Err(code) = task.await {
                let _ = weak.update(cx, |this, cx| {
                    this.message = Some((false, tr::failed_with(code.to_owned())));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// The switch, what is in place, and the command left for a terminal.
    fn boot_start_section(&self, cx: &mut Context<Self>) -> Div {
        let state = BootStart::of(self.sign_in, self.service);
        let muted = cx.theme().muted_foreground;
        let level = match state {
            BootStart::Off => tr::label_none(),
            BootStart::SignInOnly => settings_tr::autostart_sign_in_only(),
            BootStart::ServiceOnly => settings_tr::autostart_no_tray(),
            BootStart::BeforeSignIn => settings_tr::autostart_before_login(),
        };
        let command = match state {
            BootStart::SignInOnly => crate::service::manual_install_command(&self.data_dir)
                .map(|command| (settings_tr::service_manual_hint(), command)),
            BootStart::ServiceOnly => crate::service::manual_uninstall_command(&self.data_dir)
                .map(|command| (settings_tr::autostart_remove_hint(), command)),
            _ => None,
        }
        .filter(|_| !crate::system::is_elevated());
        let line = |text: String| {
            div()
                .text_size(tokens::CAPTION)
                .text_color(muted)
                .child(prose(text))
        };
        v_flex()
            .w_full()
            .gap_2()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .text_size(tokens::BODY)
                            .font_semibold()
                            .child(settings_tr::autostart()),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_3()
                            .child(line(level.to_owned()))
                            .child(
                                Switch::new("remote-autostart")
                                    .accessibility_label(settings_tr::autostart())
                                    .checked(state != BootStart::Off)
                                    .disabled(self.pending)
                                    .on_change(cx.listener(|this, next: &bool, _, cx| {
                                        this.set_boot_start(*next, cx);
                                    })),
                            ),
                    ),
            )
            .child(line(settings_tr::autostart_summary().to_owned()))
            .children(command.map(|(hint, command)| {
                let copy = command.clone();
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(line(hint.to_owned()))
                    .child(line(command))
                    .child(
                        h_flex().child(
                            Button::new("remote-copy-command")
                                .text_label(settings_tr::service_copy_command())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                    this.message = Some((
                                        true,
                                        settings_tr::service_command_copied().to_owned(),
                                    ));
                                    cx.notify();
                                })),
                        ),
                    )
            }))
    }

    fn listener_label(state: ListenerState) -> &'static str {
        match state {
            ListenerState::Running => tr::listener_running(),
            ListenerState::Stopped => tr::listener_stopped(),
            ListenerState::Degraded => tr::listener_degraded(),
            ListenerState::StubReady => tr::listener_stub(),
        }
    }

    fn action(
        &self,
        id: &'static str,
        label: &'static str,
        request: Request,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new(id)
            .text_label(label)
            .disabled(self.pending || self.lost.is_some())
            .on_click(cx.listener(move |this, _, _, cx| this.command(request.clone(), cx)))
    }
}

impl Render for RemoteView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let dark = theme.is_dark();
        let status = self.status.clone();
        let mode = match status.run_mode {
            RunMode::Service => tr::mode_service(),
            RunMode::Headless => tr::mode_headless(),
        };
        let row = |label: &'static str, value: String| {
            h_flex()
                .w_full()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .text_size(tokens::BODY)
                        .text_color(theme.muted_foreground)
                        .child(label),
                )
                .child(
                    div()
                        .text_size(tokens::BODY)
                        .text_color(theme.foreground)
                        .child(value),
                )
        };
        let none = || tr::label_none().to_owned();
        let banner = v_flex()
            .w_full()
            .p_3()
            .gap_1()
            .rounded(tokens::ROW_RADIUS)
            .bg(palette::status_tint(theme.warning, dark))
            .border_1()
            .border_color(theme.warning.opacity(0.4))
            .child(
                div()
                    .text_size(tokens::BODY)
                    .font_semibold()
                    .text_color(theme.foreground)
                    .child(tr::banner_title()),
            )
            .child(
                div()
                    .text_size(tokens::CAPTION)
                    .text_color(theme.muted_foreground)
                    .child(prose(tr::banner_body(mode))),
            );

        let overview = v_flex()
            .w_full()
            .p_3p5()
            .gap_1p5()
            .rounded(tokens::ROW_RADIUS)
            .bg(theme.secondary)
            .border_1()
            .border_color(theme.border)
            .child(row(tr::label_engine(), format!("{:?}", status.engine)))
            .child(row(
                tr::label_listener(),
                Self::listener_label(status.listener).to_owned(),
            ))
            .child(row(tr::label_uptime(), format_uptime(status.uptime_secs)))
            .child(row(
                tr::label_connections(),
                format!(
                    "{} / {}",
                    status.active_connections, status.total_connections
                ),
            ))
            .child(row(
                tr::label_traffic(),
                format!(
                    "{} / {}",
                    crate::format::format_bytes(status.total_up_bytes),
                    crate::format::format_bytes(status.total_down_bytes)
                ),
            ))
            .child(row(
                tr::label_profile(),
                self.active_profile.clone().unwrap_or_else(none),
            ))
            .child(row(
                tr::label_last_error(),
                status.last_error.clone().unwrap_or_else(none),
            ));

        let controls = h_flex()
            .w_full()
            .flex_wrap()
            .gap_2()
            .child(self.action("remote-start", tr::btn_start(), Request::StartListener, cx))
            .child(self.action("remote-stop", tr::btn_stop(), Request::StopListener, cx))
            .child(self.action(
                "remote-restart",
                tr::btn_restart(),
                Request::RestartListener,
                cx,
            ))
            .child(self.action("remote-reload", tr::btn_reload(), Request::ReloadConfig, cx))
            .child(self.action("remote-shutdown", tr::btn_shutdown(), Request::Shutdown, cx));

        let engines: Vec<EngineBrief> = status
            .engines
            .iter()
            .filter(|engine| engine.runnable)
            .cloned()
            .collect();
        let engine_row =
            h_flex()
                .w_full()
                .flex_wrap()
                .gap_2()
                .children(engines.into_iter().enumerate().map(|(index, engine)| {
                    let selected = engine.mode == status.engine;
                    let mode = engine.mode;
                    Button::new(("remote-engine", index))
                        .text_label(engine.name)
                        .when(selected, |button| button.primary())
                        .disabled(self.pending || self.lost.is_some() || selected)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.command(Request::SwitchEngine { engine: mode }, cx);
                        }))
                }));

        let profile_row = if self.profiles.is_empty() {
            h_flex().child(
                div()
                    .text_size(tokens::CAPTION)
                    .text_color(theme.muted_foreground)
                    .child(prose(tr::no_profiles())),
            )
        } else {
            h_flex().w_full().flex_wrap().gap_2().children(
                self.profiles
                    .iter()
                    .cloned()
                    .enumerate()
                    .map(|(index, profile)| {
                        let selected = self.active_profile.as_deref() == Some(profile.id.as_str());
                        let id = profile.id;
                        Button::new(("remote-profile", index))
                            .text_label(profile.name)
                            .when(selected, |button| button.primary())
                            .disabled(self.pending || self.lost.is_some() || selected)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.command(Request::SwitchProfile { id: id.clone() }, cx);
                            }))
                    }),
            )
        };

        let log_text: Vec<String> = self
            .logs
            .iter()
            .map(|entry| format!("{} {}", entry.target, entry.message))
            .collect();
        let logs = v_flex()
            .w_full()
            .p_3()
            .gap_0p5()
            .rounded(tokens::ROW_RADIUS)
            .bg(theme.background.opacity(0.55))
            .border_1()
            .border_color(theme.border)
            .when(log_text.is_empty(), |col| {
                col.child(
                    div()
                        .text_size(tokens::CAPTION)
                        .text_color(theme.muted_foreground)
                        .child(tr::no_logs()),
                )
            })
            .children(log_text.into_iter().map(|line| {
                div()
                    .text_size(tokens::CAPTION)
                    .text_color(theme.foreground)
                    .child(line)
            }));

        let hits = v_flex()
            .w_full()
            .gap_0p5()
            .child(
                div()
                    .text_size(tokens::CAPTION)
                    .text_color(theme.muted_foreground)
                    .child(tr::hits_default(self.default_hits)),
            )
            .children(
                self.hits
                    .iter()
                    .map(|(id, count)| row_text(&theme, format!("{id}: {count}"))),
            );

        let section = |title: &'static str| {
            div()
                .text_size(tokens::BODY)
                .font_semibold()
                .text_color(theme.foreground)
                .child(title)
        };
        let notice = self
            .lost
            .clone()
            .map(|code| (false, tr::lost(code)))
            .or_else(|| self.message.clone());
        let notice_row = notice.map(|(ok, text)| {
            let color = if ok { theme.success } else { theme.danger };
            div()
                .w_full()
                .px_3()
                .py_2()
                .rounded(tokens::ROW_RADIUS)
                .bg(palette::status_tint(color, dark))
                .border_1()
                .border_color(color.opacity(0.3))
                .text_size(tokens::CAPTION)
                .text_color(color)
                .child(prose(text))
        });

        let content = v_flex()
            .w_full()
            .max_w(px(760.))
            .p_6()
            .gap_3()
            .child(banner)
            .children(notice_row)
            .child(overview)
            .child(controls)
            .child(self.boot_start_section(cx))
            .children(crate::web::has_app().then(|| {
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(
                        h_flex().child(
                            Button::new("remote-full")
                                .primary()
                                .text_label(tr::full_ui())
                                .disabled(self.lost.is_some())
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.open_full_interface(cx)),
                                ),
                        ),
                    )
                    .child(
                        div()
                            .text_size(tokens::CAPTION)
                            .text_color(theme.muted_foreground)
                            .child(prose(tr::full_ui_hint())),
                    )
            }))
            .child(section(tr::section_engines()))
            .child(engine_row)
            .child(section(tr::section_profiles()))
            .child(profile_row)
            .child(section(tr::section_hits()))
            .child(hits)
            .child(section(tr::section_logs()))
            .child(logs)
            .child(
                h_flex().w_full().justify_end().child(
                    Button::new("remote-close")
                        .text_label(tr::btn_close())
                        .on_click(|_, window, _| window.remove_window()),
                ),
            );

        v_flex()
            .id("remote-root")
            .size_full()
            .overflow_hidden()
            .font(typography::font())
            .text_size(tokens::BODY)
            .bg(palette::window_base(cx))
            .text_color(theme.foreground)
            .children(StartupErrorView::titlebar(window, cx, true))
            .child(
                div()
                    .id("remote-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .child(div().w_full().flex().justify_center().child(content)),
            )
    }
}

fn row_text(theme: &gpui_kit::component::theme::Theme, text: String) -> Div {
    div()
        .text_size(tokens::CAPTION)
        .text_color(theme.foreground)
        .child(prose(text))
}
