//! Drafts and results of the quick tools. Everything lives in this window
//! only: inputs, answers and generated passwords are never saved or logged.
use super::{convert, tr};
use crate::core::net_check::{Reached, Resolved};
use crate::problem::Problem;
use crate::ui::{fields::Field, ProxyFilterApp};
use gpui_kit::component::input::InputEvent;
use gpui_kit::*;

/// Password lengths on offer.
pub(super) const LENGTHS: [(usize, &str); 4] = [(12, "12"), (16, "16"), (24, "24"), (32, "32")];

/// One on-demand check. An answer that arrives after the input changed is
/// dropped, so a result always belongs to the text shown above it.
pub(super) struct Check<T> {
    epoch: u64,
    state: CheckState<T>,
}

pub(super) enum CheckState<T> {
    Idle,
    /// The input could not be read; nothing was sent.
    Invalid(fn() -> &'static str),
    Running,
    Done(Result<T, Problem>),
}

impl<T> Default for Check<T> {
    fn default() -> Self {
        Self {
            epoch: 0,
            state: CheckState::Idle,
        }
    }
}

impl<T> Check<T> {
    pub(super) fn state(&self) -> &CheckState<T> {
        &self.state
    }

    pub(super) fn running(&self) -> bool {
        matches!(self.state, CheckState::Running)
    }

    fn set(&mut self, state: CheckState<T>) -> u64 {
        self.epoch = self.epoch.wrapping_add(1);
        self.state = state;
        self.epoch
    }

    fn finish(&mut self, epoch: u64, result: Result<T, Problem>) {
        if self.epoch == epoch && self.running() {
            self.state = CheckState::Done(result);
        }
    }
}

/// A generated password and UUID, replaced together.
pub(super) struct Random {
    pub password: String,
    pub uuid: String,
}

pub(in crate::ui) struct State {
    pub(super) dns: Field,
    pub(super) port: Field,
    pub(super) code: Field,
    pub(super) time: Field,
    pub(super) speed: Field,
    pub(super) resolved: Check<Resolved>,
    pub(super) reached: Check<Reached>,
    pub(super) decode: bool,
    /// The speed input is in MB/s instead of Mbps.
    pub(super) megabytes: bool,
    pub(super) length: usize,
    pub(super) random: Option<Random>,
    _subs: Vec<Subscription>,
}

impl State {
    pub(in crate::ui) fn new(window: &mut Window, cx: &mut Context<ProxyFilterApp>) -> Self {
        let mut subs = Vec::new();
        let mut field =
            |value, placeholder, on_event: fn(&mut ProxyFilterApp, bool, &mut Context<_>)| {
                let field = Field::new(value, placeholder, window, cx);
                subs.push(cx.subscribe(&field.entity(), move |app, _, event, cx| {
                    match event {
                        InputEvent::Change => on_event(app, false, cx),
                        InputEvent::PressEnter { .. } => on_event(app, true, cx),
                        _ => return,
                    }
                    cx.notify();
                }));
                field
            };
        Self {
            dns: field("", tr::dns_placeholder, |app, enter, cx| {
                if enter {
                    app.run_dns_check(cx);
                } else {
                    app.quick_tools.resolved.set(CheckState::Idle);
                }
            }),
            port: field(
                crate::core::net_check::DEFAULT_CHECK_TARGET,
                tr::port_placeholder,
                |app, enter, cx| {
                    if enter {
                        app.run_port_check(cx);
                    } else {
                        app.quick_tools.reached.set(CheckState::Idle);
                    }
                },
            ),
            code: field("", tr::code_placeholder, |_, _, _| {}),
            time: field("", tr::time_placeholder, |_, _, _| {}),
            speed: field("", tr::speed_placeholder, |_, _, _| {}),
            resolved: Check::default(),
            reached: Check::default(),
            decode: false,
            megabytes: false,
            length: 16,
            random: None,
            _subs: subs,
        }
    }

    pub(in crate::ui) fn refresh(&self, window: &mut Window, cx: &mut App) {
        for field in [&self.dns, &self.port, &self.code, &self.time, &self.speed] {
            field.refresh(window, cx);
        }
    }
}

impl ProxyFilterApp {
    pub(super) fn run_dns_check(&mut self, cx: &mut Context<Self>) {
        if self.quick_tools.resolved.running() {
            return;
        }
        let Some((host, _)) = convert::target(&self.quick_tools.dns.text(cx)) else {
            self.quick_tools
                .resolved
                .set(CheckState::Invalid(tr::bad_host));
            return;
        };
        match self.core.resolve_host(host) {
            Ok(task) => {
                let epoch = self.quick_tools.resolved.set(CheckState::Running);
                self.deliver(task, epoch, |state| &mut state.resolved, cx);
            }
            Err(err) => self.problem(&err),
        }
    }

    pub(super) fn run_port_check(&mut self, cx: &mut Context<Self>) {
        if self.quick_tools.reached.running() {
            return;
        }
        let Some((host, Some(port))) = convert::target(&self.quick_tools.port.text(cx)) else {
            self.quick_tools
                .reached
                .set(CheckState::Invalid(tr::bad_port));
            return;
        };
        match self.core.check_port(host, port) {
            Ok(task) => {
                let epoch = self.quick_tools.reached.set(CheckState::Running);
                self.deliver(task, epoch, |state| &mut state.reached, cx);
            }
            Err(err) => self.problem(&err),
        }
    }

    /// Hand one finished task back to the check that started it.
    fn deliver<T: 'static>(
        &mut self,
        task: tokio::task::JoinHandle<Result<T, Problem>>,
        epoch: u64,
        check: fn(&mut State) -> &mut Check<T>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |weak, cx| {
            // The runtime drops the task only while the app is closing.
            let Ok(result) = task.await else { return };
            let _ = weak.update(cx, |app, cx| {
                check(&mut app.quick_tools).finish(epoch, result);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn generate_random(&mut self) {
        let fill = |bytes: &mut [u8]| getrandom::getrandom(bytes).is_ok();
        let mut seed = [0_u8; 16];
        let made = convert::password(self.quick_tools.length, fill)
            .filter(|_| fill(&mut seed))
            .map(|password| Random {
                password,
                uuid: convert::uuid(seed),
            });
        if made.is_none() {
            self.message(tr::random_failed());
        }
        self.quick_tools.random = made;
    }

    pub(super) fn copy_tool_text(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.message(tr::copied());
    }
}

#[cfg(test)]
mod tests {
    use super::{Check, CheckState};

    #[test]
    fn an_answer_for_an_older_input_is_dropped() {
        let mut check = Check::<u8>::default();
        let first = check.set(CheckState::Running);
        check.set(CheckState::Idle);
        check.finish(first, Ok(1));
        assert!(matches!(check.state(), CheckState::Idle));
        let second = check.set(CheckState::Running);
        check.finish(first, Ok(1));
        assert!(check.running());
        check.finish(second, Ok(2));
        assert!(matches!(check.state(), CheckState::Done(Ok(2))));
    }
}
