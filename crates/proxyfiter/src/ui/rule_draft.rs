//! Draft conversion and offline preview for the rules page.
use super::{
    fields::{fresh_id, port, Field},
    NavTab, ProxyFiterApp,
};
use anyhow::{ensure, Result};
use gpui_kit::*;
use proxyfiter_core::{FlowQuery, RoutingRule, RuleAction, TransportProtocol};

pub(super) struct RuleDraft {
    original: Option<RoutingRule>,
    pub is_default: bool,
    pub name: Field,
    pub priority: Field,
    pub processes: Field,
    pub domains: Field,
    pub cidrs: Field,
    pub ports: Field,
    pub protocol: TransportProtocol,
    pub action: RuleAction,
    pub targets_page: usize,
}

fn entries(raw: String, old: &[String]) -> Result<Vec<String>> {
    // Preserve legacy process paths containing a semicolon when editing another field.
    if raw == old.join("; ") {
        return Ok(old.to_vec());
    }
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    let values = raw
        .split(';')
        .map(|value| value.trim().to_owned())
        .collect::<Vec<_>>();
    ensure!(values.iter().all(|v| !v.is_empty()), "分号之间不能有空条件");
    Ok(values)
}

impl RuleDraft {
    pub(super) fn original_id(&self) -> Option<&str> {
        self.original.as_ref().map(|rule| rule.id.as_str())
    }

    fn build(
        original: Option<RoutingRule>,
        process: String,
        action: RuleAction,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let rule = original.as_ref();
        let mut field = |s, hint| Field::new(s, hint, window, cx);
        Self {
            name: field(
                rule.map(|r| r.name.clone())
                    .unwrap_or_else(|| process.clone()),
                "规则名称",
            ),
            priority: field(
                rule.map_or(100, |r| r.priority).to_string(),
                "数值越大越优先",
            ),
            processes: field(
                rule.map(|r| r.processes.join("; ")).unwrap_or(process),
                "进程名或完整路径，支持 * 和 ?",
            ),
            domains: field(
                rule.map(|r| r.domains.join("; ")).unwrap_or_default(),
                "example.org 或 .example.org",
            ),
            cidrs: field(
                rule.map(|r| r.cidrs.join("; ")).unwrap_or_default(),
                "192.0.2.0/24",
            ),
            ports: field(
                rule.map(|r| r.ports.join("; ")).unwrap_or_default(),
                "443; 8000-9000",
            ),
            protocol: rule.map_or(TransportProtocol::Any, |r| r.protocol),
            original,
            action,
            is_default: false,
            targets_page: 0,
        }
    }

    fn read(&self, cx: &App) -> Result<RoutingRule> {
        let mut rule = self.original.clone().unwrap_or_else(|| RoutingRule {
            id: fresh_id("rule"),
            name: String::new(),
            priority: 0,
            enabled: true,
            processes: Vec::new(),
            domains: Vec::new(),
            cidrs: Vec::new(),
            ports: Vec::new(),
            protocol: self.protocol,
            action: self.action.clone(),
            preferred_engine: None,
            anti_cheat_safe: false,
            hit_count: 0,
        });
        rule.name = self.name.text(cx);
        ensure!(!rule.name.is_empty(), "请输入规则名称");
        rule.priority = self
            .priority
            .text(cx)
            .parse()
            .map_err(|_| anyhow::anyhow!("优先级必须是整数"))?;
        rule.processes = entries(self.processes.text(cx), &rule.processes)?;
        rule.domains = entries(self.domains.text(cx), &rule.domains)?;
        rule.cidrs = entries(self.cidrs.text(cx), &rule.cidrs)?;
        rule.ports = entries(self.ports.text(cx), &rule.ports)?;
        rule.protocol = self.protocol;
        rule.action.clone_from(&self.action);
        ensure!(
            rule.protocol != TransportProtocol::Any
                || !rule.processes.is_empty()
                || !rule.domains.is_empty()
                || !rule.cidrs.is_empty()
                || !rule.ports.is_empty(),
            "请至少设置一项条件；兜底行为请编辑默认动作"
        );
        Ok(rule)
    }
}

impl ProxyFiterApp {
    pub(super) fn begin_rule(
        &mut self,
        source: Option<RoutingRule>,
        process: String,
        action: RuleAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.rule.is_some() {
            self.navigate(NavTab::Rules);
            self.error("已有未完成的规则，请先保存或放弃编辑");
        } else {
            self.navigate(NavTab::Rules);
            self.confirm = None;
            self.interfaces = None;
            self.rule = Some(RuleDraft::build(source, process, action, window, cx));
            self.open_rule_editor();
        }
        cx.notify();
    }

    pub(super) fn save_rule(&mut self, cx: &App) {
        let Some(draft) = &self.rule else { return };
        let mut cfg = self.core.config.read().clone();
        if draft.is_default {
            cfg.default_action.clone_from(&draft.action);
        } else {
            let rule = match draft.read(cx) {
                Ok(rule) => rule,
                Err(err) => return self.error(err),
            };
            if draft.original.is_some() {
                let Some(target) = cfg.rules.iter_mut().find(|r| r.id == rule.id) else {
                    return self.error("原规则已不存在，请放弃编辑后重试");
                };
                *target = rule;
            } else {
                cfg.rules.push(rule);
            }
        }
        if self.apply(cfg, "已保存分流设置，新连接将使用更新后的规则。") {
            self.close_rule_editor();
        }
    }
}

pub(super) struct TestFlow {
    pub process: Field,
    pub target: Field,
    pub port: Field,
    pub protocol: TransportProtocol,
    pub result: Option<String>,
}

impl TestFlow {
    pub(super) fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            process: Field::new("", "留空模拟未识别进程", window, cx),
            target: Field::new("", "域名或 IP", window, cx),
            port: Field::new("443", "1–65535", window, cx),
            protocol: TransportProtocol::Tcp,
            result: None,
        }
    }
}

impl ProxyFiterApp {
    pub(super) fn preview_rule(&mut self, cx: &App) {
        let test = &self.tester;
        let process = test.process.text(cx);
        let target = test.target.text(cx);
        let ip = target.parse().ok();
        let protocol = test.protocol;
        let port = port(&test.port.text(cx));
        self.tester.result = None;
        if target.is_empty()
            || target.contains(['/', ' ', '@'])
            || (ip.is_none() && target.contains(':'))
        {
            return self.error("请输入域名或 IP，不要附带协议、端口或路径");
        }
        let port = match port {
            Ok(v) => v,
            Err(e) => return self.error(e),
        };
        let name = process.rsplit(['/', '\\']).next().unwrap_or_default();
        let decision = self.core.rule_engine.preview(&FlowQuery {
            process_name: name,
            process_path: &process,
            dst_domain: ip.is_none().then_some(&target),
            dst_ip: ip,
            dst_port: port,
            protocol,
        });
        self.message("规则试算已完成，不会建立连接或增加命中数。");
        self.tester.result = Some(format!(
            "上次试算 · {} / {process} / {target} / {port} → {} · {}",
            protocol.label(),
            decision.rule_name,
            decision.action.summary()
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::entries;

    #[test]
    fn selector_edits_do_not_silently_broaden_or_split_legacy_paths() {
        assert!(entries("a;;b".into(), &[]).is_err());
        assert_eq!(entries("a; b".into(), &[]).unwrap(), ["a", "b"]);
        assert_eq!(entries("a;b".into(), &["a;b".into()]).unwrap(), ["a;b"]);
    }
}
