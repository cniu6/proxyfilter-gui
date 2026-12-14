//! Built-in rule templates.
crate::i18n::catalog! {
    template = "Templates", "模板";
    template_menu_hint = "Create a rule from a common template (opens a draft, not saved automatically)", "从常用模板新建规则（打开草稿，不自动保存）";
    need_draft = "Save or discard the current edit first", "请先保存或放弃当前编辑";

    dns_direct = "Direct DNS", "DNS 直连";
    dns_direct_hint = "Direct DNS · port 53", "DNS 直连 · 端口 53";
    local_lan_direct = "Direct for local and LAN", "本机与局域网直连";
    proxy_core_direct = "Proxy core anti-loop direct", "代理核心防环直连";
    block_quic = "Block QUIC", "阻断 QUIC";
    block_quic_hint = "Block QUIC · UDP 443", "阻断 QUIC · UDP 443";
    anti_loop_direct = "Anti-loop · proxy core direct", "防止循环 · 代理核心直连";
}
