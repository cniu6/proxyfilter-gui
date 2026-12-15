use crate::registry::reserved::reserved_engine;
use anyhow::Result;
use proxyfilter_core::NicBindingPolicy;

/// Reserved policy identifiers, not implemented system-wide routing strategies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectNicStrategy {
    KernelRoute,
    SocketBindNoRelay,
    WfpInterfacePin,
}

reserved_engine!(
    DirectNicEngine,
    DirectNic,
    "系统级网卡绑定（预留）",
    "未接管应用套接字或系统路由。Windows 可在 Mixed 规则中指定出站网卡；退出时中继连接会关闭。",
);

impl DirectNicEngine {
    /// System-wide policy enforcement is not implemented. Never acknowledge a
    /// policy as applied merely because it could be saved as a preference.
    pub fn apply_binding(&self, _policy: NicBindingPolicy) -> Result<DirectNicStrategy> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "不支持系统级网卡绑定，请使用 Mixed 指定网卡规则",
        )
        .into())
    }
}
