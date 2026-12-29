//! Clash Verge / Mihomo inspired TUN mode configuration modal.
//!
//! Exposes only real, wired settings: virtual adapter name, MTU (with quick
//! presets), IPv6 takeover, LAN/multicast bypass, two-tier adaptive `smoltcp`
//! TCP buffer profile/bounds, low-latency mode (disable Nagle), concurrent flow
//! limit, and an honest worst-case idle ring memory estimator.
use crate::i18n::{common, engines as eng_tr, tun_modal as tr};
use crate::ui::components::{hint, horizontal_rule, setting_switch_row};
use crate::ui::fields::Field;
use crate::ui::shell::overlay;
use crate::ui::widgets::prose::prose;
use crate::ui::widgets::resizable::{self, Spec};
use crate::ui::widgets::{
    control::{self, ControlExt},
    pill::semantic_badge,
    segmented::segmented_wrap,
};
use crate::ui::{tokens, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    scroll::ScrollableElement,
    switch::Switch,
    theme::ActiveTheme,
    v_flex, Disableable, Icon, IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::protection::FLOW_LIMIT_RANGE;
use proxyfilter_core::tun_tuning::{
    TunBufferConfig, TunStackProfile, TUN_ADAPTIVE_MAX_CEIL_KB, TUN_ADAPTIVE_MAX_FLOOR_KB,
    TUN_ADAPTIVE_MIN_CEIL_KB, TUN_ADAPTIVE_MIN_FLOOR_KB, TUN_IDLE_SHRINK_MAX_MS,
    TUN_IDLE_SHRINK_MIN_MS, TUN_RING_MAX_KB, TUN_RING_MIN_KB,
};
use proxyfilter_engine::EngineStatus;

pub(in crate::ui) struct TunModalState {
    pub(crate) tun_name: Field,
    pub(crate) tun_mtu: Field,
    pub(crate) ipv6: bool,
    pub(crate) bypass_lan: bool,
    pub(crate) profile: TunStackProfile,
    pub(crate) tcp_nodelay: bool,
    pub(crate) ring_kb: Field,
    pub(crate) adaptive_min_kb: Field,
    pub(crate) adaptive_max_kb: Field,
    pub(crate) idle_shrink_ms: Field,
    pub(crate) max_flows: Field,
    pub(crate) error: Option<&'static str>,
    /// The values the dialog opened with, to tell whether anything was edited.
    opened: String,
}

impl TunModalState {
    pub(in crate::ui) fn from_app(app: &ProxyFilterApp, window: &mut Window, cx: &mut App) -> Self {
        let cfg = app.core.config.read();
        let buf = &cfg.advanced_protection.tun_buffer;
        let (ring_kb, min_kb, max_kb, idle_ms) = buf.profile.preset_values().unwrap_or((
            buf.ring_buffer_kb,
            buf.adaptive_min_kb,
            buf.adaptive_max_kb,
            buf.idle_shrink_ms,
        ));
        let mut state = Self {
            tun_name: Field::new(
                cfg.tun_name.clone(),
                eng_tr::tun_name_placeholder,
                window,
                cx,
            ),
            tun_mtu: Field::new(
                cfg.tun_mtu.to_string(),
                eng_tr::tun_mtu_placeholder,
                window,
                cx,
            ),
            ipv6: cfg.tun_ipv6,
            bypass_lan: cfg.dns_and_leak.bypass_lan_multicast,
            profile: buf.profile,
            tcp_nodelay: buf.tcp_nodelay,
            ring_kb: Field::new(ring_kb.to_string(), || "16", window, cx),
            adaptive_min_kb: Field::new(min_kb.to_string(), || "4", window, cx),
            adaptive_max_kb: Field::new(max_kb.to_string(), || "256", window, cx),
            idle_shrink_ms: Field::new(idle_ms.to_string(), || "3000", window, cx),
            max_flows: Field::new(
                cfg.advanced_protection.max_concurrent_flows.to_string(),
                || "8192",
                window,
                cx,
            ),
            error: None,
            opened: String::new(),
        };
        state.opened = state.values(cx);
        state
    }

    fn values(&self, cx: &App) -> String {
        let fields = [
            &self.tun_name,
            &self.tun_mtu,
            &self.ring_kb,
            &self.adaptive_min_kb,
            &self.adaptive_max_kb,
            &self.idle_shrink_ms,
            &self.max_flows,
        ]
        .map(|field| field.text(cx));
        let choices = (self.ipv6, self.bypass_lan, self.profile, self.tcp_nodelay);
        format!("{fields:?} {choices:?}")
    }

    pub(in crate::ui) fn edited(&self, cx: &App) -> bool {
        self.values(cx) != self.opened
    }

    pub(crate) fn refresh_placeholders(&self, window: &mut Window, cx: &mut App) {
        self.tun_name.refresh(window, cx);
        self.tun_mtu.refresh(window, cx);
    }

    fn apply_profile_fields(
        &mut self,
        profile: TunStackProfile,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.profile = profile;
        if let Some((ring_kb, min_kb, max_kb, idle_ms)) = profile.preset_values() {
            self.ring_kb.set_text(ring_kb.to_string(), window, cx);
            self.adaptive_min_kb
                .set_text(min_kb.to_string(), window, cx);
            self.adaptive_max_kb
                .set_text(max_kb.to_string(), window, cx);
            self.idle_shrink_ms
                .set_text(idle_ms.to_string(), window, cx);
        }
        self.error = None;
    }

    fn reset_defaults(&mut self, window: &mut Window, cx: &mut App) {
        let def = TunBufferConfig::default();
        self.tun_name
            .set_text("ProxyFilter-TUN".to_owned(), window, cx);
        self.tun_mtu.set_text(
            proxyfilter_core::tun_tuning::DEFAULT_TUN_MTU.to_string(),
            window,
            cx,
        );
        self.ipv6 = false;
        self.bypass_lan = true;
        self.tcp_nodelay = def.tcp_nodelay;
        self.max_flows.set_text(
            proxyfilter_core::protection::DEFAULT_FLOW_LIMIT.to_string(),
            window,
            cx,
        );
        self.apply_profile_fields(TunStackProfile::Adaptive, window, cx);
    }

    fn preview_buffer(&self, cx: &App) -> TunBufferConfig {
        let ring = self
            .ring_kb
            .text(cx)
            .trim()
            .parse::<u16>()
            .unwrap_or(16)
            .clamp(TUN_RING_MIN_KB, TUN_RING_MAX_KB);
        let min_kb = self
            .adaptive_min_kb
            .text(cx)
            .trim()
            .parse::<u16>()
            .unwrap_or(4)
            .clamp(TUN_ADAPTIVE_MIN_FLOOR_KB, TUN_ADAPTIVE_MIN_CEIL_KB);
        let max_kb = self
            .adaptive_max_kb
            .text(cx)
            .trim()
            .parse::<u16>()
            .unwrap_or(256)
            .clamp(TUN_ADAPTIVE_MAX_FLOOR_KB, TUN_ADAPTIVE_MAX_CEIL_KB)
            .max(min_kb);
        let idle_ms = self
            .idle_shrink_ms
            .text(cx)
            .trim()
            .parse::<u32>()
            .unwrap_or(3_000)
            .clamp(TUN_IDLE_SHRINK_MIN_MS, TUN_IDLE_SHRINK_MAX_MS);
        TunBufferConfig {
            profile: self.profile,
            ring_buffer_kb: ring,
            adaptive_min_kb: min_kb,
            adaptive_max_kb: max_kb,
            idle_shrink_ms: idle_ms,
            tcp_nodelay: self.tcp_nodelay,
        }
    }
}

pub(crate) fn profile_label(profile: TunStackProfile) -> &'static str {
    match profile {
        TunStackProfile::Adaptive => tr::profile_adaptive(),
        TunStackProfile::LowMemory => tr::profile_low_memory(),
        TunStackProfile::HighThroughput => tr::profile_high_throughput(),
        TunStackProfile::Custom => tr::profile_custom(),
    }
}

fn profile_desc(profile: TunStackProfile) -> &'static str {
    match profile {
        TunStackProfile::Adaptive => tr::profile_desc_adaptive(),
        TunStackProfile::LowMemory => tr::profile_desc_low_memory(),
        TunStackProfile::HighThroughput => tr::profile_desc_high_throughput(),
        TunStackProfile::Custom => tr::profile_desc_custom(),
    }
}

fn parse_u16_in(raw: &str, min: u16, max: u16, err: &'static str) -> Result<u16, &'static str> {
    raw.trim()
        .parse::<u16>()
        .ok()
        .filter(|&v| (min..=max).contains(&v))
        .ok_or(err)
}

fn parse_u32_in(raw: &str, min: u32, max: u32, err: &'static str) -> Result<u32, &'static str> {
    raw.trim()
        .parse::<u32>()
        .ok()
        .filter(|&v| (min..=max).contains(&v))
        .ok_or(err)
}

fn format_mib(bytes: u64) -> String {
    let mib = bytes as f64 / (1024.0 * 1024.0);
    if mib >= 10.0 {
        format!("{mib:.0} MiB")
    } else {
        format!("{mib:.1} MiB")
    }
}

fn save_modal(app: &mut ProxyFilterApp, window: &mut Window, cx: &mut Context<ProxyFilterApp>) {
    let running = app.core.engine_status() != EngineStatus::Stopped;
    let Some(modal) = app.tun_modal.as_ref() else {
        return;
    };
    let name = modal.tun_name.text(cx);
    let mtu_raw = modal.tun_mtu.text(cx);
    let ipv6 = modal.ipv6;
    let bypass_lan = modal.bypass_lan;
    let profile = modal.profile;
    let tcp_nodelay = modal.tcp_nodelay;
    let ring_raw = modal.ring_kb.text(cx);
    let min_raw = modal.adaptive_min_kb.text(cx);
    let max_raw = modal.adaptive_max_kb.text(cx);
    let idle_raw = modal.idle_shrink_ms.text(cx);
    let flows_raw = modal.max_flows.text(cx);

    let result: Result<(String, u16, TunBufferConfig, u32), &'static str> = (|| {
        let trimmed_name = name.trim();
        if trimmed_name.is_empty() || trimmed_name.chars().any(char::is_control) {
            return Err(eng_tr::tun_invalid_name());
        }
        let mtu = super::parse_tun_mtu(&mtu_raw, ipv6)?;
        let flows = parse_u32_in(
            &flows_raw,
            *FLOW_LIMIT_RANGE.start(),
            *FLOW_LIMIT_RANGE.end(),
            tr::invalid_flows(),
        )?;
        let buf = if let Some((ring_kb, min_kb, max_kb, idle_ms)) = profile.preset_values() {
            TunBufferConfig {
                profile,
                ring_buffer_kb: ring_kb,
                adaptive_min_kb: min_kb,
                adaptive_max_kb: max_kb,
                idle_shrink_ms: idle_ms,
                tcp_nodelay,
            }
        } else {
            let ring_kb = parse_u16_in(
                &ring_raw,
                TUN_RING_MIN_KB,
                TUN_RING_MAX_KB,
                tr::invalid_ring(),
            )?;
            let min_kb = parse_u16_in(
                &min_raw,
                TUN_ADAPTIVE_MIN_FLOOR_KB,
                TUN_ADAPTIVE_MIN_CEIL_KB,
                tr::invalid_min(),
            )?;
            let max_kb = parse_u16_in(
                &max_raw,
                TUN_ADAPTIVE_MAX_FLOOR_KB,
                TUN_ADAPTIVE_MAX_CEIL_KB,
                tr::invalid_max(),
            )?;
            if min_kb > max_kb {
                return Err(tr::invalid_max());
            }
            let idle_ms = parse_u32_in(
                &idle_raw,
                TUN_IDLE_SHRINK_MIN_MS,
                TUN_IDLE_SHRINK_MAX_MS,
                tr::invalid_idle(),
            )?;
            TunBufferConfig {
                profile: TunStackProfile::Custom,
                ring_buffer_kb: ring_kb,
                adaptive_min_kb: min_kb,
                adaptive_max_kb: max_kb,
                idle_shrink_ms: idle_ms,
                tcp_nodelay,
            }
        };
        Ok((trimmed_name.to_owned(), mtu, buf, flows))
    })();

    let (next_name, next_mtu, next_buf, next_flows) = match result {
        Ok(v) => v,
        Err(msg) => {
            if let Some(m) = &mut app.tun_modal {
                m.error = Some(msg);
            }
            cx.notify();
            return;
        }
    };

    app.change_config(
        tr::saved(),
        window,
        cx,
        move |cfg| {
            // While running, structural adapter fields stay locked to match UI state.
            if !running {
                cfg.tun_name = next_name;
                cfg.tun_mtu = next_mtu;
                cfg.tun_ipv6 = ipv6;
                cfg.advanced_protection.tun_buffer = next_buf;
            } else {
                cfg.advanced_protection.tun_buffer.tcp_nodelay = next_buf.tcp_nodelay;
                if cfg.advanced_protection.tun_buffer.profile == TunStackProfile::Custom {
                    cfg.advanced_protection.tun_buffer.adaptive_min_kb = next_buf.adaptive_min_kb;
                    cfg.advanced_protection.tun_buffer.adaptive_max_kb = next_buf.adaptive_max_kb;
                    cfg.advanced_protection.tun_buffer.idle_shrink_ms = next_buf.idle_shrink_ms;
                }
            }
            cfg.dns_and_leak.bypass_lan_multicast = bypass_lan;
            cfg.advanced_protection.max_concurrent_flows = next_flows;
        },
        |this, ok, cx| {
            if ok {
                this.tun_modal = None;
                cx.notify();
            }
        },
    );
}

fn field_row(label: &'static str, note: Option<&'static str>, input: Div, cx: &App) -> Div {
    let theme = cx.theme();
    v_flex()
        .gap_1()
        .child(
            h_flex()
                .flex_wrap()
                .items_center()
                .gap_x_3()
                .gap_y_1p5()
                .child(
                    div()
                        .w(px(196.))
                        .max_w_full()
                        .flex_shrink_0()
                        .text_size(tokens::BODY)
                        .font_medium()
                        .text_color(theme.foreground)
                        .child(label),
                )
                .child(div().flex_1().min_w(px(140.)).child(input)),
        )
        .when_some(note, |col, text| col.child(hint(text, cx)))
}

const SPEC: Spec = Spec {
    key: "tun",
    width: 680.,
    height: None,
    share: (0.45, 0.),
    most: (900., 0.),
    least: (460., 320.),
};

pub(crate) fn render(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Option<Stateful<Div>> {
    let modal = app.tun_modal.as_ref()?;
    let theme = cx.theme().clone();
    let running = app.core.engine_status() != EngineStatus::Stopped;
    let is_custom = modal.profile == TunStackProfile::Custom;

    let preview_buf = modal.preview_buffer(cx);
    let preview_flows = modal
        .max_flows
        .text(cx)
        .trim()
        .parse::<u32>()
        .unwrap_or(proxyfilter_core::protection::DEFAULT_FLOW_LIMIT)
        .clamp(*FLOW_LIMIT_RANGE.start(), *FLOW_LIMIT_RANGE.end());
    let capped_flows = preview_flows.min(proxyfilter_core::protection::TUN_FLOW_CAP);
    let preview_mtu = modal
        .tun_mtu
        .text(cx)
        .trim()
        .parse::<u16>()
        .unwrap_or(proxyfilter_core::tun_tuning::DEFAULT_TUN_MTU);
    let current_peak = preview_buf.estimate_peak_ring_bytes(capped_flows, preview_mtu);
    let legacy_peak = TunBufferConfig::legacy_peak_ring_bytes(capped_flows);
    let saved_label = if current_peak <= legacy_peak && legacy_peak > 0 {
        let pct = ((legacy_peak - current_peak) * 100) / legacy_peak;
        format!("{pct}%")
    } else {
        "0%".to_owned()
    };

    let header = h_flex()
        .flex_shrink_0()
        .items_center()
        .justify_between()
        .gap_3()
        .px_4()
        .py_3()
        .border_b_1()
        .border_color(theme.border)
        .child(
            h_flex()
                .items_center()
                .gap_2p5()
                .child(
                    Icon::new(AssetIcon::Network)
                        .with_size(px(18.))
                        .text_color(theme.primary),
                )
                .child(
                    v_flex()
                        .gap_0p5()
                        .child(
                            div()
                                .text_size(tokens::SECTION_TITLE)
                                .font_semibold()
                                .text_color(theme.foreground)
                                .child(tr::modal_title()),
                        )
                        .child(hint(tr::modal_subtitle(), cx)),
                ),
        )
        .child(
            Button::new("tun-modal-close")
                .ghost()
                .icon(IconName::Close)
                .accessibility_label(common::close())
                .tooltip(common::close())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.request_close_tun_modal(cx);
                })),
        );

    let mtu_presets =
        h_flex()
            .gap_1p5()
            .flex_wrap()
            .children([1280u16, 1400, 1500, 9000].into_iter().map(|preset| {
                let active = modal.tun_mtu.text(cx).trim() == preset.to_string();
                Button::new(("tun-mtu-preset", preset as usize))
                    .disabled(running)
                    .when(active, |b| b.primary())
                    .text_label(preset.to_string())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(m) = &mut this.tun_modal {
                            m.tun_mtu.set_text(preset.to_string(), window, cx);
                            m.error = None;
                        }
                        cx.notify();
                    }))
            }));

    let profile_options: Vec<(TunStackProfile, &'static str)> = TunStackProfile::ALL
        .into_iter()
        .map(|p| (p, profile_label(p)))
        .collect();

    let body = v_flex()
        .flex_1()
        .min_h_0()
        .overflow_y_scrollbar()
        .px_4()
        .py_3()
        .gap_3()
        .when(running, |col| {
            col.child(
                div()
                    .p_2p5()
                    .rounded(tokens::SUBCARD_RADIUS)
                    .bg(theme.warning.opacity(0.12))
                    .border_1()
                    .border_color(theme.warning.opacity(0.4))
                    .text_size(tokens::CAPTION)
                    .text_color(theme.foreground)
                    .child(prose(tr::running_notice())),
            )
        })
        .child(
            v_flex()
                .gap_2p5()
                .child(
                    div()
                        .text_size(tokens::CAPTION)
                        .font_semibold()
                        .text_color(theme.muted_foreground)
                        .child(tr::section_interface()),
                )
                .child(field_row(
                    eng_tr::tun_name_label(),
                    Some(tr::adapter_name_hint()),
                    div()
                        .child(control::input(
                            &modal.tun_name.entity(),
                            eng_tr::tun_name_placeholder(),
                        ))
                        .when(running, |d| d.opacity(0.6)),
                    cx,
                ))
                .child(field_row(
                    eng_tr::tun_mtu_label(),
                    Some(tr::mtu_hint()),
                    v_flex()
                        .gap_1p5()
                        .child(
                            div()
                                .child(control::input(
                                    &modal.tun_mtu.entity(),
                                    eng_tr::tun_mtu_placeholder(),
                                ))
                                .when(running, |d| d.opacity(0.6)),
                        )
                        .child(mtu_presets),
                    cx,
                ))
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap_4()
                        .py_1()
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_size(tokens::BODY)
                                        .font_medium()
                                        .text_color(theme.foreground)
                                        .child(tr::ipv6_label()),
                                )
                                .child(hint(tr::ipv6_hint(), cx)),
                        )
                        .child(
                            Switch::new("tun-modal-ipv6")
                                .checked(modal.ipv6)
                                .accessibility_label(tr::ipv6_label())
                                .disabled(running)
                                .on_change(cx.listener(|this, v: &bool, _, cx| {
                                    if let Some(m) = &mut this.tun_modal {
                                        m.ipv6 = *v;
                                        m.error = None;
                                    }
                                    cx.notify();
                                })),
                        ),
                )
                .child(setting_switch_row(
                    "tun-modal-bypass-lan",
                    tr::bypass_lan_label(),
                    tr::bypass_lan_hint(),
                    modal.bypass_lan,
                    cx.listener(|this, v: &bool, _, cx| {
                        if let Some(m) = &mut this.tun_modal {
                            m.bypass_lan = *v;
                        }
                        cx.notify();
                    }),
                    cx,
                )),
        )
        .child(horizontal_rule(cx))
        .child(
            v_flex()
                .gap_2p5()
                .child(
                    div()
                        .text_size(tokens::CAPTION)
                        .font_semibold()
                        .text_color(theme.muted_foreground)
                        .child(tr::section_stack()),
                )
                .child(hint(tr::stack_honest_note(), cx))
                .child(
                    v_flex()
                        .gap_1p5()
                        .child(
                            div()
                                .text_size(tokens::BODY)
                                .font_medium()
                                .text_color(theme.foreground)
                                .child(tr::profile_label()),
                        )
                        .child(segmented_wrap(
                            "tun-modal-profile",
                            &profile_options,
                            modal.profile,
                            |this, next, window, cx| {
                                if this.core.engine_status() != EngineStatus::Stopped {
                                    return;
                                }
                                if let Some(m) = &mut this.tun_modal {
                                    m.apply_profile_fields(next, window, cx);
                                }
                                cx.notify();
                            },
                            cx,
                        ))
                        .child(hint(profile_desc(modal.profile), cx)),
                )
                .child(setting_switch_row(
                    "tun-modal-nodelay",
                    tr::nodelay_label(),
                    tr::nodelay_hint(),
                    modal.tcp_nodelay,
                    cx.listener(|this, v: &bool, _, cx| {
                        if let Some(m) = &mut this.tun_modal {
                            m.tcp_nodelay = *v;
                        }
                        cx.notify();
                    }),
                    cx,
                ))
                .when(is_custom, |col| {
                    col.child(field_row(
                        tr::ring_kb_label(),
                        None,
                        div().child(control::input(&modal.ring_kb.entity(), "16")),
                        cx,
                    ))
                    .child(field_row(
                        tr::adaptive_min_kb_label(),
                        None,
                        div().child(control::input(&modal.adaptive_min_kb.entity(), "4")),
                        cx,
                    ))
                    .child(field_row(
                        tr::adaptive_max_kb_label(),
                        None,
                        div().child(control::input(&modal.adaptive_max_kb.entity(), "256")),
                        cx,
                    ))
                    .child(field_row(
                        tr::idle_shrink_ms_label(),
                        None,
                        div().child(control::input(&modal.idle_shrink_ms.entity(), "3000")),
                        cx,
                    ))
                })
                .child(field_row(
                    tr::max_flows_label(),
                    Some(tr::max_flows_hint()),
                    div().child(control::input(&modal.max_flows.entity(), "8192")),
                    cx,
                ))
                .child(
                    v_flex()
                        .p_2p5()
                        .gap_1()
                        .rounded(tokens::SUBCARD_RADIUS)
                        .bg(theme.muted.opacity(0.45))
                        .border_1()
                        .border_color(theme.border)
                        .child(
                            h_flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .text_size(tokens::CAPTION)
                                        .font_semibold()
                                        .text_color(theme.foreground)
                                        .child(prose(tr::memory_title())),
                                )
                                .child(semantic_badge(
                                    format_mib(current_peak),
                                    if current_peak < legacy_peak {
                                        theme.success
                                    } else {
                                        theme.info
                                    },
                                    cx,
                                )),
                        )
                        .child(hint(
                            tr::memory_compare(
                                capped_flows,
                                format_mib(current_peak),
                                format_mib(legacy_peak),
                                saved_label,
                            ),
                            cx,
                        )),
                ),
        )
        .when_some(modal.error, |col, msg| {
            col.child(
                div()
                    .id("tun-modal-error")
                    .role(Role::Alert)
                    .p_2()
                    .rounded(tokens::SUBCARD_RADIUS)
                    .bg(theme.danger.opacity(0.12))
                    .border_1()
                    .border_color(theme.danger.opacity(0.4))
                    .text_size(tokens::CAPTION)
                    .text_color(theme.danger)
                    .child(msg),
            )
        });

    let footer = h_flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .px_4()
        .py_3()
        .border_t_1()
        .border_color(theme.border)
        .child(
            Button::new("tun-modal-reset")
                .ghost()
                .disabled(running)
                .text_label(tr::reset_defaults())
                .on_click(cx.listener(|this, _, window, cx| {
                    if let Some(m) = &mut this.tun_modal {
                        m.reset_defaults(window, cx);
                    }
                    cx.notify();
                })),
        )
        .child(
            h_flex()
                .gap_2()
                .child(
                    Button::new("tun-modal-cancel")
                        .text_label(common::cancel())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.request_close_tun_modal(cx);
                        })),
                )
                .child(
                    Button::new("tun-modal-save")
                        .primary()
                        .text_label(tr::save_apply())
                        .on_click(cx.listener(|this, _, window, cx| {
                            save_modal(this, window, cx);
                        })),
                ),
        );

    let dialog = v_flex()
        .id("tun-settings-dialog")
        .max_h_full()
        .rounded(tokens::CARD_RADIUS)
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, overlay::keep_focus(cx))
        .child(header)
        .child(body)
        .child(footer);

    let dialog = resizable::dialog(app, SPEC, dialog, cx);
    Some(
        div()
            .id("tun-settings-backdrop")
            .role(Role::Dialog)
            .aria_label(tr::modal_title())
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .p_6()
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(0., 0., 0., 0.52))
            .on_mouse_down(
                MouseButton::Left,
                // A stray click outside must not throw edits away.
                cx.listener(|this, _, _, cx| {
                    if this.tun_modal.as_ref().is_some_and(|m| !m.edited(cx)) {
                        this.tun_modal = None;
                        cx.notify();
                    }
                }),
            )
            .child(dialog),
    )
}
