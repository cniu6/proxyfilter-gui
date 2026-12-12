//! Mixed settings have a smaller scope than OS-wide traffic control.
mod controls;

use self::controls::{choices, toggle};
use crate::ui::components::{card, hint, section_header, stage_tag};
use crate::ui::ProxyFiterApp;
use gpui_kit::component::{h_flex, tag::Tag, v_flex, Sizable};
use gpui_kit::*;
use proxyfiter_core::{
    AdvancedProtectionConfig, DnsAndLeakConfig, Ipv6LeakPolicy, QuicFallbackPolicy, UdpPolicy,
};

/// Show Mixed-only policy and session diagnostics separately from saved OS preferences.
pub fn render(app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> impl IntoElement {
    // Build from one profile without cloning potentially large imported lists. No
    // listener borrows this guard; release it before querying the running core.
    let (left, right, login) = {
        let cfg = app.core.config.read();
        (
            detection(&cfg.advanced_protection, cx),
            routing(&cfg.advanced_protection, &cfg.dns_and_leak, cx),
            cfg.autostart.launch_on_login,
        )
    };
    let settings = if app.compact {
        v_flex().gap_3().child(left).child(right)
    } else {
        h_flex()
            .gap_3()
            .items_stretch()
            .child(left.flex_1().min_w_0())
            .child(right.flex_1().min_w_0())
    };
    v_flex()
        .gap_3()
        .child(diagnostics(app, cx))
        .child(settings)
        .child(reserved(app, login, cx))
}

fn diagnostics(app: &ProxyFiterApp, cx: &App) -> Div {
    let counts = app.core.loop_guard.diagnostics();
    let events = [
        ("自身回环", counts.self_loops),
        ("TCP 频次超限", counts.connection_bursts),
        ("DNS 重复超限", counts.dns_loops),
        ("DNS 类型受限", counts.dns_type_blocks),
        ("DNS 格式错误", counts.malformed_dns),
    ];
    card(cx)
        .child(section_header(
            "Mixed 防护 · 本次运行拦截次数",
            "仅在 Mixed 运行时处理客户端发来的 HTTP CONNECT 和 SOCKS5 流量，不接管系统网络。",
            None,
            cx,
        ))
        .child(
            h_flex().flex_wrap().gap_2().children(
                events.into_iter().map(|(label, count)| {
                    Tag::secondary().small().child(format!("{label}  {count}"))
                }),
            ),
        )
}

fn detection(adv: &AdvancedProtectionConfig, cx: &Context<ProxyFiterApp>) -> Div {
    let limits = &adv.loop_detection;
    card(cx)
        .child(section_header(
            "连接与 DNS 循环检测",
            "即使关闭频次检测，仍会阻止连接回到自身监听端口或所选上游。",
            None,
            cx,
        ))
        .child(toggle(
            "sw-inf-conn-loop",
            "限制重复 TCP 连接",
            "按目标主机和端口计数，超过上限后拒绝新连接。",
            limits.infinite_connection_loop_detection,
            |cfg, on| {
                cfg.advanced_protection
                    .loop_detection
                    .infinite_connection_loop_detection = on
            },
            cx,
        ))
        .child(toggle(
            "sw-inf-dns-loop",
            "限制重复 DNS 查询",
            "按域名、查询类型和类别计数，不区分客户端。",
            limits.infinite_dns_loop_detection,
            |cfg, on| {
                cfg.advanced_protection
                    .loop_detection
                    .infinite_dns_loop_detection = on
            },
            cx,
        ))
        .child(choices(
            "burst-window",
            format!("时间窗 · {} 秒", limits.burst_window_secs),
            limits.burst_window_secs,
            [(2, "2 秒"), (5, "5 秒"), (10, "10 秒")],
            |cfg, value| cfg.advanced_protection.loop_detection.burst_window_secs = value,
            cx,
        ))
        .child(choices(
            "burst-limit",
            format!("上限 · {} 次", limits.burst_max_conns_per_target),
            limits.burst_max_conns_per_target,
            [(20, "20 次"), (40, "40 次"), (80, "80 次")],
            |cfg, value| {
                cfg.advanced_protection
                    .loop_detection
                    .burst_max_conns_per_target = value
            },
            cx,
        ))
        .child(hint("两项共用阈值，分别计数。高并发时可能误拦。", cx))
        .child(toggle(
            "sw-block-non-aaaa",
            "代理 DNS 仅允许 A 和 AAAA 查询",
            "仅限制经上游代理的查询，不限制直连查询类型。",
            adv.block_non_a_aaaa_dns_over_proxy,
            |cfg, on| cfg.advanced_protection.block_non_a_aaaa_dns_over_proxy = on,
            cx,
        ))
        .child(hint(
            "DNS 检查仅覆盖 TCP / UDP 的 53 端口，不检查 DoH 或 DoT。",
            cx,
        ))
}

fn routing(
    adv: &AdvancedProtectionConfig,
    dns: &DnsAndLeakConfig,
    cx: &Context<ProxyFiterApp>,
) -> Div {
    let ipv6_guard =
        adv.dns_ip_leak_protection && dns.ipv6_policy == Ipv6LeakPolicy::BlockIpv6WhenProxyIsV4;
    card(cx)
        .child(section_header(
            "UDP 与连接策略",
            "UDP 仅支持本机 SOCKS5 UDP ASSOCIATE。上游须为已启用 UDP 的无认证 SOCKS5 节点。",
            None,
            cx,
        ))
        .child(choices(
            "udp-pol",
            "UDP",
            adv.udp_policy,
            [
                (UdpPolicy::BypassUdp, "仅直连"),
                (UdpPolicy::ProxyUdpViaSocks5, "仅代理"),
                (UdpPolicy::BlockQuic443OnRuleMatch, "禁用 443"),
                (UdpPolicy::BlockAllUdpOnRuleMatch, "全禁"),
            ],
            |cfg, value| cfg.advanced_protection.udp_policy = value,
            cx,
        ))
        .child(choices(
            "quic-pol",
            "UDP 443（含 QUIC）",
            dns.quic_policy,
            [
                (QuicFallbackPolicy::DirectUdp, "仅直连"),
                (QuicFallbackPolicy::ProxyOverSocks5Udp, "仅代理"),
                (QuicFallbackPolicy::DropUdp443ToForceTcp, "禁用"),
            ],
            |cfg, value| cfg.dns_and_leak.quic_policy = value,
            cx,
        ))
        .child(hint(
            "只限制规则选定的路线，不会改为直连。443 端口须同时满足两项策略。空闲超时最长 24 小时。",
            cx,
        ))
        .child(choices(
            "udp-idle",
            format!("空闲超时 · {} 秒", dns.udp_session_timeout_secs),
            dns.udp_session_timeout_secs,
            [(60, "60 秒"), (180, "180 秒"), (300, "300 秒")],
            |cfg, value| cfg.dns_and_leak.udp_session_timeout_secs = value,
            cx,
        ))
        .child(toggle(
            "sw-ipv6-guard",
            "阻止通过 IPv4 代理访问 IPv6 地址",
            "只检查明确指定的 IPv6 目标，不改变系统双栈设置。",
            ipv6_guard,
            |cfg, on| {
                cfg.advanced_protection.dns_ip_leak_protection = on;
                if on {
                    cfg.dns_and_leak.ipv6_policy = Ipv6LeakPolicy::BlockIpv6WhenProxyIsV4;
                }
            },
            cx,
        ))
        .child(toggle(
            "sw-handle-direct",
            "记录直连明细",
            "关闭后，新的直连仍计入总量，但不保留连接和应用明细。",
            adv.handle_direct_connections,
            |cfg, on| cfg.advanced_protection.handle_direct_connections = on,
            cx,
        ))
}

fn reserved(app: &ProxyFiterApp, login: bool, cx: &Context<ProxyFiterApp>) -> Div {
    card(cx)
        .child(section_header(
            "系统集成与预留功能",
            "此版本不写入系统启动项、系统代理或路由表。",
            Some(stage_tag(app.core.platform.stage()).into_any_element()),
            cx,
        ))
        .child(toggle(
            "sw-autostart-login",
            "登录时启动（仅保存偏好）",
            "此开关只修改应用配置，不代表系统已注册或会自动启动。",
            login,
            |cfg, on| cfg.autostart.launch_on_login = on,
            cx,
        ))
        .child(hint(
            "尚未启用：托盘、系统服务、跨用户接管、TUN 严格路由、配置加密及 HTTP 兼容选项。",
            cx,
        ))
        .child(hint(
            "DNS 接管、FakeIP、引导解析和进程名豁免也仅为预留配置。",
            cx,
        ))
}
