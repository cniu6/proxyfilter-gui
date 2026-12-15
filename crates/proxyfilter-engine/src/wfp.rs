use crate::registry::reserved::reserved_engine;

reserved_engine!(
    WfpFirewallEngine,
    WfpFirewall,
    "Windows WFP 防火墙（预留）",
    "未实现系统防火墙规则管理，不安装或修改筛选器。",
);

reserved_engine!(
    WfpCalloutRedirectEngine,
    WfpCalloutRedirect,
    "Windows WFP Callout（预留）",
    "未实现系统流量重定向，不加载驱动或修改系统策略。",
);
