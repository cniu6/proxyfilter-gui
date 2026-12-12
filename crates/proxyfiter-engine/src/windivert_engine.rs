use crate::registry::reserved::reserved_engine;

reserved_engine!(
    WinDivertEngine,
    WinDivert,
    "Windows WinDivert（预留）",
    "未实现透明流量接管，不加载驱动或捕获系统流量。",
);
