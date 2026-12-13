//! Localized profile review. Keep raw profiles, free-form labels and paths out of previews.
use crate::i18n::common;
use proxyfiter_core::{AppConfig, EngineMode, ExportFormat, RuleAction};

crate::i18n::catalog! {
    current_profile = "Current profile", "当前配置";
    formats = "TOML and JSON include the full profile. PPX and Clash / Mihomo YAML support a subset of routing rules. Local preferences and usage stay on this device.", "TOML 与 JSON 包含完整配置，PPX 和 Clash / Mihomo YAML 仅支持部分路由规则。本机偏好和用量不随配置导出。";
    selected(format) = "Selected {format}", "已选择 {format}";
    preview = "Preview clipboard", "读取剪贴板并预览";
    import_profile = "Import profile", "导入配置";
    preview_hint = "Copy a profile in the selected format first. Previewing does not change your settings.", "请先复制所选格式的配置文本。预览不会更改运行中的设置。";
    routing_hint = "Only nodes, rules and the default action will be replaced. Listener and protection settings stay unchanged.", "只替换节点、规则与默认动作，保留本机监听和防护等设置。";
    replace_hint = "This replaces the current profile. Changing the listener address disconnects active clients.", "确认后将替换当前配置。更换监听地址会中断现有连接。";
    replace_routes = "Replace routes", "确认替换路由";
    allow_pac = "Import and allow local PAC", "确认导入并允许本机 PAC";
    replace_profile = "Replace profile", "确认替换配置";
    cancel_import = "Cancel import", "取消导入";
    canceled = "Import canceled. No changes were made.", "已取消导入，当前配置未改变。";
    export_profile = "Export current profile", "导出当前配置";
    export_hint = "Exports include node addresses and rules. Keep the file private and share it only with trusted recipients.", "导出包含节点地址和规则。请妥善保存，不要分享给不可信的接收方。";
    export_file(extension) = "Export {extension} file", "导出 {extension} 文件";
    saved(folder, file) = "Saved under the data folder: exports/{folder}/{file}", "已保存至数据目录：exports/{folder}/{file}";
    copy_profile = "Copy profile", "复制当前配置";
    copied = "Profile copied to the clipboard.", "已复制当前配置。";
    unsaved = "Save or discard unfinished rule, node or listener edits first.", "请先保存或放弃未完成的规则、节点或监听地址编辑。";
    empty_clipboard = "The clipboard contains no profile text.", "剪贴板中没有配置文本。";
    ready = "Review the summary below. Nothing will change until you confirm.", "配置已解析。请核对下方摘要，确认后才会应用。";
    imported = "Imported the reviewed profile.", "已导入预览中的配置。";
    details(version, engine, nodes, rules, enabled, bindings) = "Profile v{version} · {engine} · Nodes: {nodes} · Rules: {rules} ({enabled} enabled) · Bindings: {bindings}", "配置 v{version} · {engine} · {nodes} 个节点 · {rules} 条规则（启用 {enabled}） · {bindings} 项网卡绑定";
    routing(address, action) = "Listener: {address} · Default action: {action}", "监听：{address} · 默认动作：{action}";
    pac_allowed = "Local PAC URL allowed while running. The system proxy is unchanged.", "已授权在运行时提供本机 PAC 地址，不改系统代理。";
    pac_unconfirmed = "Local PAC requires confirmation and will not start automatically.", "尚未确认，不会自动启动本机 PAC。";
    fixed_proxy = "Selected proxy", "指定代理";
    fixed_nic = "Selected interface", "指定网卡";
    adaptive_direct = "Adaptive proxy, direct fallback allowed", "自适应代理，允许回退直连";
    adaptive_strict = "Adaptive proxy, no direct fallback", "自适应代理，不回退直连";
}

/// Keep each format paired with the same button index in both locales.
pub(crate) fn choices() -> [(ExportFormat, &'static str); 4] {
    use ExportFormat::*;
    [
        (Toml, "TOML"),
        (Json, "JSON"),
        (ProxifierPpx, "Proxifier PPX"),
        (ClashYaml, "Clash YAML"),
    ]
}

/// An external routing import never changes local PAC consent.
pub(crate) fn confirmation(external: bool, cfg: &AppConfig) -> &'static str {
    if external {
        replace_routes()
    } else if cfg.active_engine == EngineMode::SystemProxyPac && cfg.manual_pac_enabled {
        allow_pac()
    } else {
        replace_profile()
    }
}

/// Rebuild text at render time so a reviewed profile is not localized in storage.
pub(crate) fn summary(cfg: &AppConfig, engine: &str) -> Vec<String> {
    let action = match &cfg.default_action {
        RuleAction::Direct => common::direct(),
        RuleAction::Block => common::block(),
        RuleAction::Proxy(_) => fixed_proxy(),
        RuleAction::DirectNic(_) => fixed_nic(),
        RuleAction::AdaptiveGroup {
            fallback_direct: true,
            ..
        } => adaptive_direct(),
        RuleAction::AdaptiveGroup { .. } => adaptive_strict(),
    };
    let mut lines = vec![
        details(
            cfg.schema_version,
            engine,
            cfg.proxies.len(),
            cfg.rules.len(),
            cfg.rules.iter().filter(|r| r.enabled).count(),
            cfg.nic_bindings.len(),
        ),
        routing(&cfg.mixed_listen_addr, action),
    ];
    if cfg.active_engine == EngineMode::SystemProxyPac {
        lines.push(
            if cfg.manual_pac_enabled {
                pac_allowed()
            } else {
                pac_unconfirmed()
            }
            .into(),
        );
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::{choices, confirmation, summary};
    use crate::i18n::{with_locale, Locale};
    use proxyfiter_core::{AppConfig, EngineMode, ExportFormat, RuleAction};

    #[test]
    fn same_review_can_switch_language_without_exposing_identifiers() {
        let profile = AppConfig {
            mixed_listen_addr: "[::1]:8181".into(),
            default_action: RuleAction::Proxy("private-node-name".into()),
            ..Default::default()
        };
        for (locale, title, action) in [
            (Locale::En, "Profile v", "Selected proxy"),
            (Locale::Zh, "配置 v", "指定代理"),
        ] {
            with_locale(locale, || {
                let text = summary(&profile, "Mixed").join("\n");
                assert!(
                    text.contains(title) && text.contains(action) && text.contains("[::1]:8181")
                );
                assert!(!text.contains("private-node-name"));
                assert_eq!(
                    choices().map(|(format, _)| format),
                    [
                        ExportFormat::Toml,
                        ExportFormat::Json,
                        ExportFormat::ProxifierPpx,
                        ExportFormat::ClashYaml
                    ]
                );
            });
        }
    }

    #[test]
    fn both_languages_distinguish_adaptive_fallback_without_printing_candidate_ids() {
        for (locale, allowed, strict) in [
            (Locale::En, "direct fallback allowed", "no direct fallback"),
            (Locale::Zh, "允许回退直连", "不回退直连"),
        ] {
            with_locale(locale, || {
                for (fallback_direct, expected) in [(true, allowed), (false, strict)] {
                    let profile = AppConfig {
                        default_action: RuleAction::AdaptiveGroup {
                            candidates: vec!["private-candidate".into()],
                            fallback_direct,
                            max_latency_ms: 80,
                        },
                        ..Default::default()
                    };
                    let text = summary(&profile, "Mixed").join("\n");
                    assert!(text.contains(expected));
                    assert!(!text.contains("private-candidate"));
                }
            });
        }
    }

    #[test]
    fn distinguish_pac_opt_in_from_external_routes_and_unconfirmed_profiles() {
        for (locale, consent, routes, unconfirmed) in [
            (
                Locale::En,
                "allow local PAC",
                "Replace routes",
                "requires confirmation",
            ),
            (Locale::Zh, "允许本机 PAC", "确认替换路由", "尚未确认"),
        ] {
            with_locale(locale, || {
                let mut cfg = AppConfig {
                    active_engine: EngineMode::SystemProxyPac,
                    manual_pac_enabled: true,
                    ..Default::default()
                };
                assert!(confirmation(false, &cfg).contains(consent));
                assert_eq!(confirmation(true, &cfg), routes);
                cfg.manual_pac_enabled = false;
                assert!(!confirmation(false, &cfg).contains(consent));
                assert!(summary(&cfg, "PAC").last().unwrap().contains(unconfirmed));
            });
        }
    }
}
