use crate::registry::reserved::reserved_engine;

reserved_engine!(
    TunEngine,
    Tun,
    "TUN 虚拟网卡（预留）",
    "未实现虚拟网卡数据通路，不加载驱动或修改系统路由。",
);
