use crate::registry::reserved::reserved_engine;

reserved_engine!(
    WinsockHookEngine,
    WinsockHook,
    "Windows Winsock Hook（预留）",
    "未实现应用接管，不加载 DLL 或修改其他进程。",
);
