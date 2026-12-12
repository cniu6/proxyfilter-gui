use crate::ui::ProxyFiterApp;
use crate::ui::components::{card, section_header, setting_switch_row, stage_tag};
use gpui_kit::component::{
    Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    tag::Tag,
    theme::ActiveTheme,
    v_flex,
};
use gpui_kit::*;
use proxyfiter_core::{DnsResolutionMode, Ipv6LeakPolicy, UdpPolicy};

pub fn render(app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> impl IntoElement {
    let theme = cx.theme();
    let cfg = app.core.config.read().clone();
    let dns = &cfg.dns_and_leak;
    let adv = &cfg.advanced_protection;
    let boot = &cfg.autostart;
    let plat = app.core.platform.capabilities();
    let plat_stage = app.core.platform.stage();

    let header_card = card(cx)
        .child(section_header(
            "Proxifier 级高级防护 · Xray DNS 防环回 · 多平台自启动预留",
            "覆盖无限连接/DNS循环检测、非 A/AAAA 查询阻断、UDP 四策略、泄漏防护与后续更新包非破坏性预留位",
            Some(
                Tag::success()
                    .small()
                    .child(format!(
                        "LoopGuard 已拦截 {} 次 · FakeIP {} 条",
                        app.core.loop_guard.prevented_loops(),
                        app.core.fake_ip_pool.entry_count()
                    ))
                    .into_any_element(),
            ),
            cx,
        ));

    let loop_and_leak_card = card(cx)
        .child(section_header(
            "无限循环检测与 DNS / IP 防泄漏（已接入 Mixed 真实数据面）",
            "对照 Proxifier 高级菜单全项实现，并针对 Xray/Mihomo 共存场景增加自动豁免而非粗暴关闭解析",
            None,
            cx,
        ))
        .child(setting_switch_row(
            "sw-inf-conn-loop",
            "无限连接循环检测 (Infinite Connection Loop Detection)",
            "禁止连接回跳至本地监听端口，并拦截同一 (Host, Port) 在时间窗内的爆发式循环建连",
            adv.loop_detection.infinite_connection_loop_detection,
            cx.listener(|this, checked, _, cx| {
                this.core
                    .config
                    .write()
                    .advanced_protection
                    .loop_detection
                    .infinite_connection_loop_detection = *checked;
                this.hot_reload_now("已更新无限连接循环检测开关");
                cx.notify();
            }),
            cx,
        ))
        .child(setting_switch_row(
            "sw-inf-dns-loop",
            "无限名称解析循环检测 (Infinite DNS Loop Detection)",
            "与 Xray / Mihomo / sing-box 并存时自动免疫代理内核与 svchost:53，不触发 Proxifier 式弹窗断网",
            adv.loop_detection.infinite_dns_loop_detection,
            cx.listener(|this, checked, _, cx| {
                this.core
                    .config
                    .write()
                    .advanced_protection
                    .loop_detection
                    .infinite_dns_loop_detection = *checked;
                this.hot_reload_now("已更新无限 DNS 解析循环检测开关");
                cx.notify();
            }),
            cx,
        ))
        .child(setting_switch_row(
            "sw-dns-ip-leak",
            "DNS 与 IP 泄漏防护模式",
            "开启后在代理仅支持 IPv4 时阻断 IPv6 直连逃逸，避免双栈浏览器泄漏真实出口 IP",
            adv.dns_ip_leak_protection,
            cx.listener(|this, checked, _, cx| {
                this.core
                    .config
                    .write()
                    .advanced_protection
                    .dns_ip_leak_protection = *checked;
                this.hot_reload_now("已更新 DNS 与 IP 防泄漏模式");
                cx.notify();
            }),
            cx,
        ))
        .child(setting_switch_row(
            "sw-block-non-aaaa",
            "通过代理时阻止非 A / AAAA DNS 查询",
            "阻断 DNS Type 65 (HTTPS/SVCB)、TXT、SRV 查询防止 DoH/ECH 泄漏或异常探测",
            adv.block_non_a_aaaa_dns_over_proxy,
            cx.listener(|this, checked, _, cx| {
                this.core
                    .config
                    .write()
                    .advanced_protection
                    .block_non_a_aaaa_dns_over_proxy = *checked;
                this.hot_reload_now("已更新非 A/AAAA DNS 查询拦截策略");
                cx.notify();
            }),
            cx,
        ))
        .child(setting_switch_row(
            "sw-handle-direct",
            "处理直接连接 (Handle Direct Connections)",
            "直连命中时记录连接日志与流量统计；关闭则跳过直连流表写入以追求极限零开销",
            adv.handle_direct_connections,
            cx.listener(|this, checked, _, cx| {
                this.core
                    .config
                    .write()
                    .advanced_protection
                    .handle_direct_connections = *checked;
                this.hot_reload_now("已更新直接连接处理策略");
                cx.notify();
            }),
            cx,
        ))
        .child(setting_switch_row(
            "sw-strict-route",
            "TUN strict_route 与 Chrome CIG 沙箱自动退避",
            "防 Win11 多网卡 DHCP DNS 泄漏，遇到 Chrome CIG 禁止注入时自动切换非注入路线",
            dns.strict_route_anti_dns_leak,
            cx.listener(|this, checked, _, cx| {
                {
                    let mut c = this.core.config.write();
                    c.dns_and_leak.strict_route_anti_dns_leak = *checked;
                    c.dns_and_leak.cig_sandbox_auto_fallback = *checked;
                }
                this.hot_reload_now("已更新 strict_route 与 CIG 防护策略");
                cx.notify();
            }),
            cx,
        ));

    let udp_and_dns_mode = card(cx)
        .child(section_header(
            "UDP / QUIC 四模式与 DNS 解析策略",
            "对应 Proxifier 高级菜单全部 UDP 选项 + 原生 SOCKS5/SS UDP 转发模式",
            None,
            cx,
        ))
        .child(h_flex().flex_wrap().gap_2().children(
            UdpPolicy::all().iter().copied().enumerate().map(|(idx, pol)| {
                let active = adv.udp_policy == pol;
                let btn = Button::new(("udp-pol", idx))
                    .small()
                    .label(pol.label())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.core.config.write().advanced_protection.udp_policy = pol;
                        this.hot_reload_now(format!("切换 UDP 策略：{}", pol.label()));
                        cx.notify();
                    }));
                if active { btn.primary() } else { btn.outline() }
            }),
        ))
        .child(h_flex().flex_wrap().gap_2().children(
            [
                DnsResolutionMode::CoexistWithUpstreamCore,
                DnsResolutionMode::BuiltInFakeIp,
                DnsResolutionMode::SmartRemoteWithBootstrap,
                DnsResolutionMode::SystemDirect,
            ]
            .into_iter()
            .enumerate()
            .map(|(idx, mode)| {
                let active = dns.dns_mode == mode;
                let btn = Button::new(("dns-mode", idx))
                    .small()
                    .label(mode.label())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_dns_mode(mode);
                        cx.notify();
                    }));
                if active { btn.primary() } else { btn.outline() }
            }),
        ))
        .child(
            h_flex()
                .gap_2()
                .child(
                    Button::new("btn-ipv6-cycle")
                        .outline()
                        .small()
                        .label(format!("IPv6 策略: {}", dns.ipv6_policy.label()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let next = match this.core.config.read().dns_and_leak.ipv6_policy {
                                Ipv6LeakPolicy::BlockIpv6WhenProxyIsV4 => Ipv6LeakPolicy::DualStack,
                                Ipv6LeakPolicy::DualStack => Ipv6LeakPolicy::DirectIpv6,
                                Ipv6LeakPolicy::DirectIpv6 => {
                                    Ipv6LeakPolicy::BlockIpv6WhenProxyIsV4
                                }
                            };
                            this.core.config.write().dns_and_leak.ipv6_policy = next;
                            this.hot_reload_now(format!("切换 IPv6 策略：{}", next.label()));
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("btn-burst-limit")
                        .outline()
                        .small()
                        .label(format!(
                            "环回阈值: {} 次/{}s",
                            adv.loop_detection.burst_max_conns_per_target,
                            adv.loop_detection.burst_window_secs
                        ))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let next = match this
                                .core
                                .config
                                .read()
                                .advanced_protection
                                .loop_detection
                                .burst_max_conns_per_target
                            {
                                20 => 40,
                                40 => 80,
                                _ => 20,
                            };
                            this.core
                                .config
                                .write()
                                .advanced_protection
                                .loop_detection
                                .burst_max_conns_per_target = next;
                            this.hot_reload_now(format!("调整循环检测阈值为 {next} 次/窗"));
                            cx.notify();
                        })),
                ),
        );

    let autostart_and_reserved = card(cx)
        .child(section_header(
            format!("开机自启动、多系统生命周期与预留接口 ({})", plat.os_name),
            format!(
                "自启动通道: {}  |  系统服务: {}  |  系统代理: {}",
                plat.autostart_mechanism, plat.service_mechanism, plat.system_proxy_mechanism
            ),
            Some(stage_tag(plat_stage).into_any_element()),
            cx,
        ))
        .child(setting_switch_row(
            "sw-autostart-login",
            "开机自动启动 (预留多系统 PlatformHooks)",
            "配置持久化至 Schema v2，后期更新包可直接启用 Windows Run/计划任务、macOS LaunchAgents 与 Linux XDG",
            boot.launch_on_login,
            cx.listener(|this, checked, _, cx| {
                this.core.config.write().autostart.launch_on_login = *checked;
                let msg = this
                    .core
                    .platform
                    .apply_autostart(&this.core.config.read().autostart)
                    .unwrap_or_default();
                this.hot_reload_now(msg);
                cx.notify();
            }),
            cx,
        ))
        .child(setting_switch_row(
            "sw-autostart-tray",
            "启动时最小化至系统托盘 & 自动开启分流",
            "配合未来托盘模块可实现静默驻留与关闭窗口释放 GPU 显存",
            boot.start_minimized_to_tray,
            cx.listener(|this, checked, _, cx| {
                this.core.config.write().autostart.start_minimized_to_tray = *checked;
                this.hot_reload_now("已保存托盘最小化启动偏好");
                cx.notify();
            }),
            cx,
        ))
        .child(setting_switch_row(
            "sw-scope-services",
            "处理 Windows 系统服务与其他用户流量 (预留)",
            "对应 Proxifier「服务及其他用户(S)...」，将在 Phase 2/3 内核拦截器就绪后生效",
            adv.service_scope.handle_system_services,
            cx.listener(|this, checked, _, cx| {
                this.core
                    .config
                    .write()
                    .advanced_protection
                    .service_scope
                    .handle_system_services = *checked;
                this.hot_reload_now("已保存系统服务接管偏好（待内核引擎接入）");
                cx.notify();
            }),
            cx,
        ))
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(format!(
                    "已预留字段: 配置加密={} (KDF={}) · HTTP兼容Proxy-Agent={} · Schema v{}",
                    adv.profile_encryption.enabled,
                    adv.profile_encryption.kdf_algorithm,
                    adv.http_proxy_compat.custom_proxy_agent,
                    cfg.schema_version
                )),
        );

    v_flex()
        .gap_4()
        .child(header_card)
        .child(loop_and_leak_card)
        .child(udp_and_dns_mode)
        .child(autostart_and_reserved)
}
