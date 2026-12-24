//! The small tools: one input and its answers, each filling a tab of its own.
use super::state::{Check, CheckState, LENGTHS};
use super::{convert, tr};
use crate::ui::components::{card, horizontal_rule, section_header};
use crate::ui::fields::Field;
use crate::ui::tokens::{BODY, CAPTION, CONTROL_DENSE_H};
use crate::ui::widgets::{
    control::{self, ControlExt},
    dense_table::icon_action,
    segmented::segmented_wrap,
};
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{button::Button, h_flex, theme::ActiveTheme, v_flex, Disableable};
use gpui_kit::*;
use std::net::IpAddr;

/// Inputs and answers stay this narrow, so a value sits near its copy button
/// on a wide window.
const FORM_W: Pixels = px(1200.);

type Cx<'a> = Context<'a, ProxyFilterApp>;

/// What a result line shows.
enum Value {
    /// Nothing entered or asked yet.
    None,
    /// Something to read but not to copy.
    Note(SharedString),
    /// A check that passed, or input or a check that failed.
    Good(SharedString),
    Bad(SharedString),
    /// An answer with a copy button.
    Text(String),
}

/// A tool's card: what it is for, the input, then the answers under a rule.
fn tool(
    title: &'static str,
    about: &'static str,
    input: impl IntoElement,
    answers: Div,
    cx: &App,
) -> Div {
    card(cx)
        .gap_3()
        .child(section_header(title, about, None, cx))
        .child(div().w_full().max_w(FORM_W).child(input))
        .child(horizontal_rule(cx))
        .child(answers.w_full().max_w(FORM_W))
}

/// The input on the left, its button or unit switch on the right.
fn entry(field: &Field, label: &'static str, action: impl IntoElement) -> Div {
    h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(control::input(&field.entity(), label)),
        )
        .child(div().flex_shrink_0().child(action))
}

/// A local answer can take less than the clock resolves.
fn took(ms: u32) -> Value {
    Value::Note(match ms {
        0 => tr::under_one_milli().into(),
        ms => tr::millis(ms).into(),
    })
}

/// Result lines sit closer together than the card's other parts.
fn answers() -> Div {
    v_flex().min_w_0().gap_0p5()
}

fn line(id: impl Into<ElementId>, label: &'static str, value: Value, cx: &Cx) -> Stateful<Div> {
    let id = id.into();
    let theme = cx.theme();
    let (text, color, copy): (SharedString, Hsla, Option<String>) = match value {
        Value::None => ("—".into(), theme.muted_foreground, None),
        Value::Note(text) => (text, theme.foreground, None),
        Value::Good(text) => (text, theme.success, None),
        Value::Bad(text) => (text, theme.danger, None),
        Value::Text(text) => (text.clone().into(), theme.foreground, Some(text)),
    };
    h_flex()
        .id(id.clone())
        .role(Role::Label)
        .aria_label(if label.is_empty() {
            text.to_string()
        } else {
            format!("{label} · {text}")
        })
        .w_full()
        .min_w_0()
        .min_h(CONTROL_DENSE_H)
        .items_center()
        .gap_2()
        .child(
            div()
                .w(px(76.))
                .flex_shrink_0()
                .text_size(CAPTION)
                .text_color(theme.muted_foreground)
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(BODY)
                .text_color(color)
                .child(text),
        )
        .children(copy.map(|text| {
            icon_action((id, "copy"), AssetIcon::Copy, tr::copy()).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.copy_tool_text(text.clone(), cx);
                    cx.notify();
                },
            ))
        }))
}

fn check_button<T>(
    id: &'static str,
    label: &'static str,
    check: &Check<T>,
    run: fn(&mut ProxyFilterApp, &mut Cx),
    cx: &Cx,
) -> Button {
    Button::new(id)
        .text_label(if check.running() {
            tr::waiting()
        } else {
            label
        })
        .disabled(check.running())
        .on_click(cx.listener(move |this, _, _, cx| {
            run(this, cx);
            cx.notify();
        }))
}

/// The answer, or one note for the first line while there is none.
fn answer<T>(check: &Check<T>) -> Result<&T, Value> {
    match check.state() {
        CheckState::Idle => Err(Value::None),
        CheckState::Running => Err(Value::Note(tr::waiting().into())),
        CheckState::Invalid(reason) => Err(Value::Bad(reason().into())),
        CheckState::Done(Ok(value)) => Ok(value),
        CheckState::Done(Err(problem)) => Err(Value::Bad(
            tr::failed(problem.text(), problem.code()).into(),
        )),
    }
}

/// One line per address, so each can be copied alone; the family is named once.
fn family_lines(family: &'static str, v4: bool, ips: &[IpAddr], cx: &Cx) -> Vec<Stateful<Div>> {
    let found: Vec<_> = ips.iter().filter(|ip| ip.is_ipv4() == v4).collect();
    if found.is_empty() {
        return vec![line(
            family,
            family,
            Value::Note(tr::none_found().into()),
            cx,
        )];
    }
    found
        .into_iter()
        .enumerate()
        .map(|(index, ip)| {
            let label = if index == 0 { family } else { "" };
            line((family, index), label, Value::Text(ip.to_string()), cx)
        })
        .collect()
}

pub(super) fn dns(app: &ProxyFilterApp, cx: &Cx) -> Div {
    let tools = &app.quick_tools;
    let answers = match answer(&tools.resolved) {
        Ok(found) => {
            let list = [("IPv4", true), ("IPv6", false)]
                .into_iter()
                .fold(answers(), |list, (family, v4)| {
                    list.children(family_lines(family, v4, &found.ips, cx))
                });
            list.child(line("quick-dns-time", tr::took(), took(found.ms), cx))
        }
        Err(note) => answers()
            .child(line("quick-dns-v4", "IPv4", note, cx))
            .child(line("quick-dns-v6", "IPv6", Value::None, cx))
            .child(line("quick-dns-time", tr::took(), Value::None, cx)),
    };
    tool(
        tr::dns_title(),
        tr::dns_hint(),
        entry(
            &tools.dns,
            tr::dns_title(),
            check_button(
                "quick-dns-run",
                tr::dns_run(),
                &tools.resolved,
                ProxyFilterApp::run_dns_check,
                cx,
            ),
        ),
        answers,
        cx,
    )
}

pub(super) fn port(app: &ProxyFilterApp, cx: &Cx) -> Div {
    let tools = &app.quick_tools;
    let (result, address, took) = match answer(&tools.reached) {
        Ok(hit) => (
            Value::Good(tr::port_open().into()),
            Value::Text(hit.ip.to_string()),
            took(hit.ms),
        ),
        Err(note) => (note, Value::None, Value::None),
    };
    tool(
        tr::port_title(),
        tr::port_hint(),
        entry(
            &tools.port,
            tr::port_title(),
            check_button(
                "quick-port-run",
                tr::port_run(),
                &tools.reached,
                ProxyFilterApp::run_port_check,
                cx,
            ),
        ),
        answers()
            .child(line("quick-port-result", tr::result(), result, cx))
            .child(line("quick-port-address", tr::address(), address, cx))
            .child(line("quick-port-time", tr::took(), took, cx)),
        cx,
    )
}

pub(super) fn code(app: &ProxyFilterApp, cx: &Cx) -> Div {
    let tools = &app.quick_tools;
    let input = tools.code.raw_text(cx);
    let decoded = |text: Option<String>, problem: &'static str| {
        text.map_or(Value::Bad(problem.into()), Value::Text)
    };
    let (base64, url) = if input.is_empty() {
        (Value::None, Value::None)
    } else if tools.decode {
        let input = input.trim();
        (
            decoded(convert::base64_decode(input), tr::not_base64()),
            decoded(convert::url_decode(input), tr::not_url()),
        )
    } else {
        (
            Value::Text(convert::base64_encode(&input)),
            Value::Text(convert::url_encode(&input)),
        )
    };
    tool(
        tr::code_title(),
        tr::code_hint(),
        entry(
            &tools.code,
            tr::code_title(),
            segmented_wrap(
                "quick-code-mode",
                &[(false, tr::encode()), (true, tr::decode())],
                tools.decode,
                |app, decode, _, _| app.quick_tools.decode = decode,
                cx,
            ),
        ),
        answers()
            .child(line("quick-code-base64", "Base64", base64, cx))
            .child(line("quick-code-url", "URL", url, cx)),
        cx,
    )
}

pub(super) fn time(app: &ProxyFilterApp, cx: &Cx) -> Div {
    let input = app.quick_tools.time.text(cx);
    let at = if input.is_empty() {
        Some(chrono::Utc::now())
    } else {
        convert::instant(&input)
    };
    let [local, utc, seconds, millis] = match at {
        Some(at) => [
            Value::Text(convert::local_text(at)),
            Value::Text(convert::utc_text(at)),
            Value::Text(at.timestamp().to_string()),
            Value::Text(at.timestamp_millis().to_string()),
        ],
        None => [
            Value::Bad(tr::bad_time().into()),
            Value::None,
            Value::None,
            Value::None,
        ],
    };
    tool(
        tr::time_title(),
        tr::time_hint(),
        control::input(&app.quick_tools.time.entity(), tr::time_title()),
        answers()
            .child(line("quick-time-local", tr::local_time(), local, cx))
            .child(line("quick-time-utc", "UTC", utc, cx))
            .child(line("quick-time-seconds", tr::seconds(), seconds, cx))
            .child(line("quick-time-millis", tr::milliseconds(), millis, cx)),
        cx,
    )
}

fn duration(seconds: u64) -> String {
    match seconds {
        0..=59 => tr::only_seconds(seconds),
        60..=3599 => tr::minutes(seconds / 60, seconds % 60),
        _ => tr::hours(seconds / 3600, seconds % 3600 / 60),
    }
}

pub(super) fn speed(app: &ProxyFilterApp, cx: &Cx) -> Div {
    let tools = &app.quick_tools;
    let input = tools.speed.text(cx);
    let [bits, bytes, system, download] = match convert::Speed::parse(&input, tools.megabytes) {
        Some(speed) => [
            Value::Text(format!("{} Mbps", speed.megabits())),
            Value::Text(format!("{} MB/s", speed.megabytes())),
            Value::Text(format!("{} MiB/s", speed.mebibytes())),
            Value::Note(duration(speed.seconds_for(1.)).into()),
        ],
        None if input.is_empty() => [Value::None, Value::None, Value::None, Value::None],
        None => [
            Value::Bad(tr::bad_speed().into()),
            Value::None,
            Value::None,
            Value::None,
        ],
    };
    tool(
        tr::speed_title(),
        tr::speed_hint(),
        entry(
            &tools.speed,
            tr::speed_title(),
            segmented_wrap(
                "quick-speed-unit",
                &[(false, "Mbps"), (true, "MB/s")],
                tools.megabytes,
                |app, megabytes, _, _| app.quick_tools.megabytes = megabytes,
                cx,
            ),
        ),
        answers()
            .child(line("quick-speed-bits", tr::bits(), bits, cx))
            .child(line("quick-speed-bytes", tr::bytes(), bytes, cx))
            .child(line("quick-speed-system", tr::system_unit(), system, cx))
            .child(line(
                "quick-speed-download",
                tr::download_time(),
                download,
                cx,
            )),
        cx,
    )
}

pub(super) fn random(app: &ProxyFilterApp, cx: &Cx) -> Div {
    let tools = &app.quick_tools;
    let (password, uuid) = match &tools.random {
        Some(made) => (
            Value::Text(made.password.clone()),
            Value::Text(made.uuid.clone()),
        ),
        None => (Value::None, Value::None),
    };
    tool(
        tr::random_title(),
        tr::random_hint(),
        h_flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(segmented_wrap(
                "quick-random-length",
                &LENGTHS,
                tools.length,
                |app, length, _, _| app.quick_tools.length = length,
                cx,
            ))
            .child(
                Button::new("quick-random-run")
                    .icon(AssetIcon::RefreshCw)
                    .text_label(tr::random_run())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.generate_random();
                        cx.notify();
                    })),
            ),
        answers()
            .child(line("quick-random-password", tr::password(), password, cx))
            .child(line("quick-random-uuid", "UUID", uuid, cx)),
        cx,
    )
}
