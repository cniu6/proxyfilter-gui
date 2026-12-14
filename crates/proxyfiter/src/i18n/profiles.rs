//! Localized saved-profile library, import review and inline forms.
//! Keep raw configurations, user names and paths out of previews; render only
//! counts, neutral action labels and catalog text in either language.
#[cfg(test)]
use proxyfiter_core::ExportFormat;
use proxyfiter_core::{AppConfig, EngineMode};

pub(crate) mod diff;
pub(crate) mod form;
mod library;
pub(crate) mod ops;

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

    // Saved-profile library, rows and inline forms
    library_title = "Profile library", "配置档案";
    library_hint = "Profiles contain only nodes, rules and the default action. Listener, engine, PAC consent and protection settings stay on this device.", "档案只包含节点、规则与默认动作；监听地址、引擎、手动 PAC 授权与防护等本机设置不随档案切换。";
    unarchived = "The current configuration has not been saved as a profile.", "当前配置尚未保存为档案";
    save_as = "Save current as a profile", "保存当前为新档案";
    new_blank = "New blank profile", "新建空白档案";
    refresh = "Refresh", "刷新";
    retry = "Retry", "重试";
    read_error(reason) = "Could not read profiles: {reason}", "读取档案失败：{reason}";
    reading = "Reading…", "读取中…";
    empty_library = "No profiles yet. Use New blank profile or Save current as a profile above.", "暂无档案，可点击右上角新建空白档案或保存当前配置。";
    current_badge = "Current", "当前";
    modified(time) = "Modified: {time}", "修改：{time}";
    switch = "Switch", "切换";
    copy = "Copy", "复制";
    rename = "Rename", "重命名";
    export = "Export", "导出";
    collapse_export = "Hide export", "收起导出";
    export_tip = "Only this profile's routing is exported; native formats do not carry the active-profile flag.", "导出只包含该档案的路由内容；原生格式不携带活动档案标记。";
    store_file = "Save to exports/", "存入 exports/";
    collapse = "Collapse", "收起";
    delete_active_tip = "Switch to another profile first", "请先切换到其它档案";
    corrupt_fallback = "This profile cannot be read", "档案无法读取";

    // Current-configuration card and library row summaries
    active_label(name) = "Active profile: {name}", "活动档案：{name}";
    unarchived_name = "Not archived", "未归档";
    row_summary(nodes, rules, enabled, action) = "{nodes} nodes · {rules} rules ({enabled} enabled) · Default: {action}", "{nodes} 个节点 · {rules} 条规则（启用 {enabled}）· 默认：{action}";
    fallback_title = "Unreadable profile", "无法读取的档案";

    // Inline name form, imported profile name and operation results
    name_form_label = "Profile name", "档案名称";
    import_name_label = "Profile name (used by Import as profile only)", "档案名称（仅「导入为新档案」使用）";
    form_ok = "OK", "确定";
    form_cancel = "Cancel", "取消";
    name_empty = "Enter a profile name", "请输入档案名称";
    name_too_long = "Profile name is too long", "档案名称过长";
    name_limit = "Profile limit reached", "档案数量已达上限";
    name_duplicate = "A profile with that name already exists", "档案名称已存在";
    saved_blank(name) = "Created blank profile \"{name}\". Switch to it from the list.", "已创建空白档案「{name}」，可在列表中切换";
    saved_current(name) = "Saved as profile \"{name}\".", "已保存为配置档案「{name}」";
    renamed(name) = "Renamed the profile to \"{name}\".", "档案已重命名为「{name}」";
    copied_as(name) = "Copied as \"{name}\".", "已复制为「{name}」";
    deleted = "Profile deleted.", "档案已删除";
    draft_blocks_save = "Save or discard the current edit before saving a profile.", "请先保存或放弃当前编辑，再保存配置档案";
    exported_file(path) = "Exported: {path}", "已导出：{path}";

    // Import-as-profile and switching
    import_as = "Import as profile", "导入为新档案";
    import_as_tip = "Save as a new profile without changing the running configuration", "只保存为新档案，不改变当前运行配置";
    imported_as(name) = "Imported as \"{name}\". Switch to it from Profile library above.", "已导入为新档案「{name}」，可在上方「配置档案」中切换";
    native_hint = "Native formats include the listener and protection settings: importing as a profile discards them, while replacing the current configuration applies them.", "原生格式包含本机监听与防护等设置：导入为新档案时会被丢弃，替换当前配置时会一并替换。";
    external_hint = "External formats contain only routing content; listener and protection settings stay unchanged.", "外部格式只包含路由内容，本机监听与防护等设置不受影响。";
    import_as_hint = "Import as profile saves only nodes, rules and the default action; listener and protection settings are not imported.", "「导入为新档案」只保存节点、规则与默认动作；本机监听与防护等设置不会导入。";
    diff_nodes(before, after) = "Nodes: {before} → {after}", "节点：{before} → {after}";
    diff_rules(before, after, enabled_before, enabled_after) = "Rules: {before} → {after} (enabled {enabled_before} → {enabled_after})", "规则：{before} → {after}（启用 {enabled_before} → {enabled_after}）";
    diff_action(before, after) = "Default action: {before} → {after}", "默认动作：{before} → {after}";
    diff_rich_fields = "Contains new rule fields (interface / UDP override / any-host match)", "包含新规则字段（出口网卡 / UDP 分设 / 任一匹配主机）";
    diff_unchanged = "Routing content matches the current profile.", "路由内容与当前配置一致";
    switch_blocked = "Save or discard the unfinished edit or import preview before switching profiles.", "请先保存或放弃未完成的编辑或导入预览，再切换配置档案";
    switched = "Profile switched.", "已切换配置档案";
    switched_with_backup(name) = "Profile switched. The previous routing was saved as \"{name}\".", "已切换配置档案，已备份为「{name}」";
}

/// Keep each format paired with the same button index in both locales.
#[cfg(test)]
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
    let action = library::action_text(&cfg.default_action);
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
    #[cfg(test)]
    use proxyfiter_core::ExportFormat;
    use proxyfiter_core::{AppConfig, EngineMode, RuleAction};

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
